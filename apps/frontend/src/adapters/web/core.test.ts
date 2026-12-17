import { Buffer } from "node:buffer";
import { afterEach, describe, expect, it, vi } from "vitest";
import { invoke, toBase64 } from "./core";
import { clearRemoteBaseUrl, setRemoteBaseUrl } from "./remote-base-url";
import { installProfileSession } from "@/features/profiles/session";
import { assetPreviewError } from "@/pages/activity/import/utils/asset-preview-error";

afterEach(() => {
  clearRemoteBaseUrl();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it.each([
  [408, "timeout"],
  [504, "timeout"],
  [413, "too_large"],
])("keeps HTTP %s useful when the response is empty or non-JSON", async (status, kind) => {
  installProfileSession({ profileId: "test", scopeId: "scope-test" });
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  vi.stubGlobal(
    "fetch",
    vi.fn().mockResolvedValue(new Response("<html>private proxy diagnostic</html>", { status })),
  );
  const error = await invoke("preview_import_assets", { candidates: [] }).catch((error) => error);
  expect(assetPreviewError(error)).toEqual({ kind, httpStatus: status });
  expect(String(error)).not.toContain("private proxy");
});

it("distinguishes an asset-preview connection failure from backend errors", async () => {
  installProfileSession({ profileId: "test", scopeId: "scope-test" });
  vi.stubGlobal("fetch", vi.fn().mockRejectedValue(new TypeError("private network diagnostic")));
  const error = await invoke("preview_import_assets", { candidates: [] }).catch((error) => error);
  expect(assetPreviewError(error)).toEqual({ kind: "network" });
  expect(String(error)).not.toContain("private network");
});

it.each(["BACKUP_REAUTHENTICATION_REQUIRED", "BACKUP_MANUAL_LIMIT"])(
  "keeps the reviewed backup code from HTTP without diagnostic text (%s)",
  async (errorCode) => {
    installProfileSession({ profileId: "test", scopeId: "scope-test" });
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(
        new Response(
          JSON.stringify({
            code: 400,
            errorCode,
            message: "FAKE-KEY-2531 /private/portfolio.db",
          }),
          { status: 400 },
        ),
      ),
    );
    const error = await invoke("cloud_backup_capture").catch((cause: unknown) => cause);
    expect(error).toHaveProperty("errorCode", errorCode);
    expect(error).toHaveProperty("outcomeUnknown", false);
    expect(String(error)).not.toContain("FAKE-KEY");
    expect(JSON.stringify(error)).not.toContain("/private");
  },
);

it("keeps the unapproved host code from the addon network endpoint", async () => {
  installProfileSession({ profileId: "test", scopeId: "scope-test" });
  const fetch = vi.fn().mockResolvedValue(
    new Response(
      JSON.stringify({
        code: 400,
        errorCode: "ADDON_HOST_NOT_APPROVED",
        message: "The add-on's network host is not approved.",
      }),
      { status: 400 },
    ),
  );
  vi.stubGlobal("fetch", fetch);
  const error = await invoke("addon_network_request", {
    addonId: "bank-addon",
    request: { url: "https://api.example.com/v1" },
  }).catch((cause: unknown) => cause);
  expect(String(fetch.mock.calls[0][0])).toContain("/addons/bank-addon/network/request");
  expect(error).toHaveProperty("errorCode", "ADDON_HOST_NOT_APPROVED");
});

it.each(["internal_error", "future_error", undefined])(
  "does not log or throw raw HTTP error messages (%s) and preserves outcomeUnknown",
  async (errorCode) => {
    installProfileSession({ profileId: "test", scopeId: "scope-test" });
    const log = vi.spyOn(console, "error").mockImplementation(() => undefined);
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue({
        ok: false,
        status: 500,
        statusText: "Internal Server Error",
        json: () =>
          Promise.resolve({
            code: 500,
            errorCode,
            message: "FAKE-KEY-2531 /private/portfolio.db",
          }),
      }),
    );
    const error = await invoke("get_settings").catch((error: unknown) => error);
    expect(error).toHaveProperty("errorCode", "internal_error");
    expect(error).toHaveProperty("outcomeUnknown", true);
    expect(String(error)).not.toContain("FAKE-KEY");
    expect(JSON.stringify(log.mock.calls)).not.toContain("FAKE-KEY");
  },
);

describe("toBase64", () => {
  it.each([0, 1, 2, 3, 256, 32767, 32768, 32769, 65535, 65536, 65537])(
    "encodes %i bytes with correct padding across chunk boundaries",
    (length) => {
      const bytes = Uint8Array.from({ length }, (_, index) => index % 256);
      const expected = Buffer.from(bytes).toString("base64");

      expect(toBase64(bytes)).toBe(expected);
      expect(toBase64(Array.from(bytes))).toBe(expected);
    },
  );

  it("encodes only the bytes within an offset view", () => {
    const bytes = Uint8Array.from({ length: 65545 }, (_, index) => index % 256);
    const view = bytes.subarray(3, bytes.length - 5);

    expect(toBase64(view)).toBe(Buffer.from(view).toString("base64"));
  });

  it("encodes a large input without exceeding function argument limits", () => {
    const bytes = Uint8Array.from({ length: 1024 * 1024 + 1 }, (_, index) => index % 256);

    expect(toBase64(bytes)).toBe(Buffer.from(bytes).toString("base64"));
  });
});

describe("invoke in Remote Mode", () => {
  it("calls the remote origin with the cookie session included", async () => {
    installProfileSession({ profileId: "test", scopeId: "scope-test" });
    setRemoteBaseUrl("https://wealth.example.com");
    const fetchMock = vi.fn().mockResolvedValue(new Response(JSON.stringify({}), { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);

    await invoke("get_settings");

    expect(fetchMock).toHaveBeenCalledWith(
      "https://wealth.example.com/api/v1/settings",
      expect.objectContaining({ credentials: "include" }),
    );
  });

  it("stays same-origin when no remote base is set", async () => {
    installProfileSession({ profileId: "test", scopeId: "scope-test" });
    const fetchMock = vi.fn().mockResolvedValue(new Response(JSON.stringify({}), { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);

    await invoke("get_settings");

    expect(fetchMock).toHaveBeenCalledWith(
      "/api/v1/settings",
      expect.objectContaining({ credentials: "same-origin" }),
    );
  });
});
