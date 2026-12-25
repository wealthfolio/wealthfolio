// @vitest-environment jsdom
import { installProfileSession } from "@/features/profiles/session";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setUnauthorizedHandler } from "@/lib/auth-token";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  logger: {
    error: vi.fn(),
  },
}));

vi.mock("./core", () => ({
  API_PREFIX: "/api/v1",
  invoke: mocks.invoke,
  logger: mocks.logger,
}));

import {
  downloadDatabaseBackup,
  exportDatabaseBackup,
  getSettings,
  inspectDatabaseBackup,
  inspectSavedDatabaseBackup,
  isAutoUpdateCheckEnabled,
  restoreDatabaseBackupImport,
  discardDatabaseBackupImport,
} from "./settings";

beforeEach(() => {
  installProfileSession({ profileId: "test", scopeId: "scope-test" });
});

afterEach(() => {
  vi.useRealTimers();
  setUnauthorizedHandler(null);
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it.each(["caller", "deadline"])(
  "keeps backup export cancellable by %s and clears its timer",
  async (cause) => {
    vi.useFakeTimers();
    const caller = new AbortController();
    const fetch = vi.fn(
      (_url, init: RequestInit) =>
        new Promise<Response>((_resolve, reject) => {
          // Real fetch rejects immediately when called with an already-aborted
          // signal. profileFetch awaits the stored session token before
          // issuing the request, so an abort issued in the same tick as
          // exportDatabaseBackup() can land before fetch is called.
          if (init.signal?.aborted) {
            reject(init.signal.reason as Error);
            return;
          }
          init.signal!.addEventListener("abort", () => reject(init.signal!.reason as Error), {
            once: true,
          });
        }),
    );
    vi.stubGlobal("fetch", fetch);
    const result = exportDatabaseBackup("backup.db", null, true, caller.signal);
    const assertion = expect(result).rejects.toMatchObject({
      name: cause === "caller" ? "AbortError" : "TimeoutError",
    });
    if (cause === "caller") caller.abort();
    else {
      await vi.advanceTimersByTimeAsync(1_919_999);
      expect(vi.getTimerCount()).toBe(1);
      await vi.advanceTimersByTimeAsync(1);
    }
    await assertion;
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(vi.getTimerCount()).toBe(0);
  },
);

it.each([401, 500])(
  "notifies the auth gate only for an unauthorized export: %s",
  async (status) => {
    const handler = vi.fn();
    setUnauthorizedHandler(handler);
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue({
        status,
        ok: false,
        json: () => Promise.resolve({ message: "Export rejected" }),
      }),
    );

    await expect(exportDatabaseBackup("backup.db", null, true)).rejects.toThrow("Export rejected");
    expect(handler).toHaveBeenCalledTimes(status === 401 ? 1 : 0);
  },
);

it("downloads the export file through profileFetch, not a plain link", async () => {
  const fetch = vi
    .fn()
    .mockResolvedValueOnce({
      ok: true,
      headers: new Headers({ "Content-Type": "application/json" }),
      json: async () => ({ id: "job-id", filename: "backup.db" }),
    })
    .mockResolvedValueOnce({
      ok: true,
      status: 200,
      headers: new Headers({ "Content-Type": "application/octet-stream" }),
      blob: async () => new Blob(["backup-bytes"]),
    });
  vi.stubGlobal("fetch", fetch);
  let target = "";
  vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (
    this: HTMLAnchorElement,
  ) {
    target = this.href;
  });
  expect(await exportDatabaseBackup("selected.db", null, true)).toBe(true);
  const [url, options] = fetch.mock.calls[0];
  expect(url).toContain("/backups/selected.db/export");
  expect(options.credentials).toBe("same-origin");
  expect(options.headers.get("X-Wealthfolio-Backup")).toBe("1");
  expect(JSON.parse(options.body)).toEqual({ password: null, unencrypted: true });
  // The export file itself comes through an authenticated fetch (a plain
  // <a href> cannot send the Authorization header and 401s in the shell).
  expect(fetch).toHaveBeenCalledTimes(2);
  expect(fetch.mock.calls[1][0]).toContain("/utilities/database/exports/job-id");
  expect(target.startsWith("blob:")).toBe(true);
});

it("downloads a stored backup through profileFetch, not a plain link", async () => {
  const fetch = vi.fn().mockResolvedValue({
    ok: true,
    status: 200,
    headers: new Headers({ "Content-Type": "application/octet-stream" }),
    blob: async () => new Blob(["backup-bytes"]),
  });
  vi.stubGlobal("fetch", fetch);
  let target = "";
  vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (
    this: HTMLAnchorElement,
  ) {
    target = this.href;
  });
  await downloadDatabaseBackup("old.db");
  expect(fetch).toHaveBeenCalledTimes(1);
  expect(fetch.mock.calls[0][0]).toContain("/utilities/database/backups/old.db/download");
  expect(target.startsWith("blob:")).toBe(true);
});

describe("web getSettings", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("propagates backend failures", async () => {
    const error = new Error("Backend unavailable");
    mocks.invoke.mockRejectedValue(error);

    await expect(getSettings()).rejects.toThrow("Backend unavailable");
    expect(mocks.logger.error).toHaveBeenCalledWith("Error fetching settings.");
  });
});

describe("web isAutoUpdateCheckEnabled", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("skips automatic checks when the setting can't be read", async () => {
    // A reload or navigation cancels the read while the page's scripts still run.
    mocks.invoke.mockRejectedValue(new TypeError("Failed to fetch"));

    expect(await isAutoUpdateCheckEnabled()).toBe(false);
    expect(mocks.logger.error).toHaveBeenCalledWith("Error checking auto-update setting.");
  });
});

it("rejects every restore entry point without making a server request", async () => {
  const fetch = vi.fn();
  vi.stubGlobal("fetch", fetch);
  await expect(inspectDatabaseBackup(new File(["backup"], "backup.db"), null)).rejects.toThrow();
  await expect(inspectSavedDatabaseBackup("backup.db")).rejects.toThrow();
  await expect(restoreDatabaseBackupImport("preview-id")).rejects.toThrow();
  await expect(discardDatabaseBackupImport("preview-id")).rejects.toThrow();
  expect(fetch).not.toHaveBeenCalled();
});
