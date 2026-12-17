import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));

vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));

import {
  loadRemoteModeConfigDetailed,
  parseRemoteModeConfig,
  serializeRemoteModeConfig,
  shouldOfferRemoteMode,
} from "./remote-mode-config";

beforeEach(() => {
  mocks.invoke.mockReset();
});

describe("parseRemoteModeConfig", () => {
  it("parses a local config", () => {
    expect(parseRemoteModeConfig(JSON.stringify({ mode: "local" }))).toEqual({
      mode: "local",
    });
  });

  it("parses a remote config", () => {
    expect(
      parseRemoteModeConfig(
        JSON.stringify({ mode: "remote", baseUrl: "https://wealth.example.com" }),
      ),
    ).toEqual({ mode: "remote", baseUrl: "https://wealth.example.com" });
  });

  it.each([
    [null],
    [undefined],
    [""],
    ["not json"],
    [JSON.stringify({})],
    [JSON.stringify({ mode: "remote" })],
    [JSON.stringify({ mode: "remote", baseUrl: "" })],
    [JSON.stringify({ mode: "remote", baseUrl: 42 })],
    [JSON.stringify({ mode: "other" })],
    // A stored URL must be a bare origin: path, credentials, query,
    // fragment, and non-http(s) schemes would strand the app in broken
    // Remote Mode (the gate would report Remote while the adapter stays
    // same-origin).
    [JSON.stringify({ mode: "remote", baseUrl: "https://wealth.example.com/api" })],
    [JSON.stringify({ mode: "remote", baseUrl: "https://user:pass@wealth.example.com" })],
    [JSON.stringify({ mode: "remote", baseUrl: "https://wealth.example.com?x=1" })],
    [JSON.stringify({ mode: "remote", baseUrl: "https://wealth.example.com#frag" })],
    [JSON.stringify({ mode: "remote", baseUrl: "tauri://localhost" })],
    [JSON.stringify({ mode: "remote", baseUrl: "ftp://wealth.example.com" })],
  ])("rejects %s", (raw) => {
    expect(parseRemoteModeConfig(raw)).toBeNull();
  });

  it("heals a trailing slash or default port instead of stranding", () => {
    expect(
      parseRemoteModeConfig(
        JSON.stringify({ mode: "remote", baseUrl: "https://wealth.example.com/" }),
      ),
    ).toEqual({ mode: "remote", baseUrl: "https://wealth.example.com" });
    expect(
      parseRemoteModeConfig(
        JSON.stringify({ mode: "remote", baseUrl: "https://wealth.example.com:443" }),
      ),
    ).toEqual({ mode: "remote", baseUrl: "https://wealth.example.com" });
  });

  it("ignores an extra baseUrl on a local config", () => {
    expect(
      parseRemoteModeConfig(
        JSON.stringify({ mode: "local", baseUrl: "https://wealth.example.com" }),
      ),
    ).toEqual({ mode: "local" });
  });

  it("round-trips through serialize", () => {
    const config = { mode: "remote", baseUrl: "https://wealth.example.com" } as const;
    expect(parseRemoteModeConfig(serializeRemoteModeConfig(config))).toEqual(config);
  });
});

describe("shouldOfferRemoteMode", () => {
  it("offers only a web build inside the Tauri shell", () => {
    expect(shouldOfferRemoteMode("web", true)).toBe(true);
    expect(shouldOfferRemoteMode("web", false)).toBe(false);
    expect(shouldOfferRemoteMode("tauri", true)).toBe(false);
    expect(shouldOfferRemoteMode("tauri", false)).toBe(false);
  });
});

describe("loadRemoteModeConfigDetailed", () => {
  it("reports an empty store", async () => {
    mocks.invoke.mockResolvedValue(null);
    expect(await loadRemoteModeConfigDetailed()).toEqual({ status: "empty" });
  });

  it("reports a valid stored remote config", async () => {
    mocks.invoke.mockResolvedValue(
      JSON.stringify({ mode: "remote", baseUrl: "https://wealth.example.com" }),
    );
    expect(await loadRemoteModeConfigDetailed()).toEqual({
      status: "ok",
      config: { mode: "remote", baseUrl: "https://wealth.example.com" },
    });
  });

  it("reports a corrupt stored value as invalid, not empty", async () => {
    mocks.invoke.mockResolvedValue(
      JSON.stringify({ mode: "remote", baseUrl: "https://wealth.example.com/api" }),
    );
    expect(await loadRemoteModeConfigDetailed()).toEqual({ status: "invalid" });
    mocks.invoke.mockResolvedValue("not json");
    expect(await loadRemoteModeConfigDetailed()).toEqual({ status: "invalid" });
  });

  it("reports a secure-store failure as an error, not empty", async () => {
    mocks.invoke.mockRejectedValue(new Error("keychain unavailable"));
    expect(await loadRemoteModeConfigDetailed()).toEqual({ status: "error" });
  });
});
