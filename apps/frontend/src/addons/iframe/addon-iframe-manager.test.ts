// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/adapters", () => ({
  isTauri: true,
  isWeb: false,
  loadAddonAsset: vi.fn(),
  logger: { debug: vi.fn(), error: vi.fn(), info: vi.fn(), trace: vi.fn(), warn: vi.fn() },
}));

vi.mock("@/addons/addons-runtime-context", () => ({
  clearAddonRegistrations: vi.fn(),
  createAddonHostAPI: vi.fn(),
  registerAddonNavItem: vi.fn(),
  registerAddonRoute: vi.fn(),
  removeAddonNavItem: vi.fn(),
  removeAddonRoute: vi.fn(),
}));

vi.mock("sonner", () => ({ toast: { error: vi.fn() } }));

import { ALLOWED_API_METHODS, AddonIframeManager } from "./addon-iframe-manager";
import {
  createPermissionGuard,
  createSDKHostAPIBridge,
  type InternalHostAPI,
} from "../type-bridge";
import { resetAddonSandboxRuntimeAssetsForTest } from "./addon-sandbox-assets";
import { setAddonLocalizationSnapshot } from "./addon-sandbox-localization";
import {
  getAddonExternalUrlConfirmation,
  mountAddonExternalUrlConfirmationDialog,
  requestAddonExternalUrlConfirmation,
  settleAddonExternalUrlConfirmation,
} from "../addon-external-url-confirm";
import { mountAddonRedirectListener, startAddonRedirectFlow } from "../addon-redirect-flow";
import { loadAddonAsset } from "@/adapters";
import { createAddonHostAPI } from "@/addons/addons-runtime-context";
import { backendError, BackendError } from "@/lib/backend-error";

const input = {
  addonId: "test-addon",
  code: "export default () => undefined",
  manifest: { id: "test-addon", name: "Test Addon", version: "1.0.0" },
};

const CHANNEL = "wealthfolio:addon-sandbox:v1";

function getSandboxFrame(addonId = input.addonId) {
  const iframe = Array.from(document.querySelectorAll("iframe")).find(
    (candidate) => new URLSearchParams(candidate.name).get("addonId") === addonId,
  );
  if (!iframe?.contentWindow) {
    throw new Error(`Sandbox iframe for ${addonId} was not created`);
  }
  return iframe;
}

function getNonce(iframe: HTMLIFrameElement) {
  return new URLSearchParams(iframe.name).get("nonce") ?? "";
}

function dispatchFromSandbox(
  iframe: HTMLIFrameElement,
  type: string,
  payload: Record<string, unknown> = {},
  source: MessageEventSource | null = iframe.contentWindow,
) {
  const addonId = new URLSearchParams(iframe.name).get("addonId") ?? "";
  window.dispatchEvent(
    new MessageEvent("message", {
      data: {
        addonId,
        channel: CHANNEL,
        nonce: getNonce(iframe),
        type,
        ...payload,
      },
      source,
    }),
  );
}

function successfulRuntimeFetch() {
  return vi.fn((request: RequestInfo | URL) => {
    const url =
      typeof request === "string" ? request : request instanceof URL ? request.href : request.url;
    return Promise.resolve(
      new Response(url.endsWith(".js") ? "runtime" : "styles", { status: 200 }),
    );
  });
}

describe("AddonIframeManager", () => {
  it.each(["SECRET_TOO_LARGE", "SECRET_STORE_UNAVAILABLE"])(
    "preserves the reviewed %s code through secret RPC without private text",
    async (code) => {
      const manager = new AddonIframeManager();
      const postMessage = vi.fn();
      const error = backendError({ errorCode: code, message: "FAKE-SECRET credential-name" });
      const runtime = {
        addonId: input.addonId,
        api: { secrets: { set: vi.fn().mockRejectedValue(error) } },
        iframe: { contentWindow: { postMessage } },
        nonce: "nonce-1",
      };
      const internals = manager as unknown as {
        dispatchMessage: (runtime: unknown, message: unknown) => Promise<void>;
      };
      await internals.dispatchMessage(runtime, {
        type: "api",
        method: "secrets.set",
        args: ["test", "dummy"],
        requestId: "secret-write",
      });
      expect(postMessage).toHaveBeenCalledWith(
        expect.objectContaining({
          type: "rpcResponse",
          ok: false,
          errorCode: code,
          error: expect.any(String) as unknown,
        }),
        "*",
      );
      expect(JSON.stringify(postMessage.mock.calls)).not.toContain("FAKE-SECRET");
      expect(JSON.stringify(postMessage.mock.calls)).not.toContain("credential-name");
    },
  );

  it.each([
    ["desktop", "ADDON_HOST_NOT_APPROVED"],
    ["web", { code: 400, errorCode: "ADDON_HOST_NOT_APPROVED", message: "Not approved" }],
  ])(
    "forwards the unapproved host code from a %s network refusal",
    async (_platform, rejection) => {
      const manager = new AddonIframeManager();
      const postMessage = vi.fn();
      const runtime = {
        addonId: input.addonId,
        api: { network: { request: vi.fn().mockRejectedValue(backendError(rejection)) } },
        iframe: { contentWindow: { postMessage } },
        nonce: "nonce-1",
      };
      const internals = manager as unknown as {
        dispatchMessage: (runtime: unknown, message: unknown) => Promise<void>;
      };
      await internals.dispatchMessage(runtime, {
        type: "api",
        method: "network.request",
        args: [{ url: "https://api.example.com/v1" }],
        requestId: "network-refused",
      });
      expect(postMessage).toHaveBeenCalledWith(
        expect.objectContaining({
          type: "rpcResponse",
          ok: false,
          errorCode: "ADDON_HOST_NOT_APPROVED",
          requestId: "network-refused",
        }),
        "*",
      );
    },
  );

  it("lets the sandbox call network.getApprovedHosts", async () => {
    const manager = new AddonIframeManager();
    const postMessage = vi.fn();
    const runtime = {
      addonId: input.addonId,
      api: { network: { getApprovedHosts: vi.fn().mockResolvedValue(["api.example.com"]) } },
      iframe: { contentWindow: { postMessage } },
      nonce: "nonce-1",
    };
    const internals = manager as unknown as {
      dispatchMessage: (runtime: unknown, message: unknown) => Promise<void>;
    };
    await internals.dispatchMessage(runtime, {
      type: "api",
      method: "network.getApprovedHosts",
      args: [],
      requestId: "approved-hosts",
    });
    expect(postMessage).toHaveBeenCalledWith(
      expect.objectContaining({
        type: "rpcResponse",
        ok: true,
        requestId: "approved-hosts",
        result: ["api.example.com"],
      }),
      "*",
    );
  });

  it("does not forward arbitrary errorCode properties", () => {
    const manager = new AddonIframeManager();
    const postMessage = vi.fn();
    const runtime = {
      addonId: input.addonId,
      iframe: { contentWindow: { postMessage } },
      nonce: "nonce-1",
    };
    const internals = manager as unknown as {
      respond: (
        runtime: unknown,
        requestId: string,
        ok: boolean,
        result: unknown,
        error: unknown,
      ) => void;
    };
    internals.respond(
      runtime,
      "failed",
      false,
      undefined,
      Object.assign(new Error("Local failure"), { errorCode: "PRIVATE-CODE" }),
    );
    expect(postMessage.mock.calls[0][0].errorCode).toBeUndefined();
    internals.respond(runtime, "normalized", false, undefined, new BackendError("PRIVATE-CODE"));
    expect(postMessage.mock.calls[1][0].errorCode).toBe("internal_error");
  });
  beforeEach(() => {
    resetAddonSandboxRuntimeAssetsForTest();
  });

  afterEach(() => {
    setAddonLocalizationSnapshot({
      locale: navigator.language || "en-US",
      timezone: Intl.DateTimeFormat().resolvedOptions().timeZone,
    });
    vi.useRealTimers();
    document.getElementById("addon-sandbox-parking")?.remove();
    vi.unstubAllGlobals();
  });

  it("generates a secure nonce without randomUUID", async () => {
    const getRandomValues = vi.fn((bytes: Uint8Array) => bytes.fill(0x12));
    vi.stubGlobal("crypto", { getRandomValues });
    const manager = new AddonIframeManager();
    const starting = manager.startAddon(input);
    const cancelled = expect(starting).rejects.toMatchObject({ name: "AddonLoadCancelled" });
    await vi.waitFor(() => expect(document.querySelector("iframe")).not.toBeNull());
    expect(getNonce(getSandboxFrame())).toBe("12121212-1212-4212-9212-121212121212");
    expect(getRandomValues).toHaveBeenCalledWith(expect.any(Uint8Array));
    await manager.stopAllAddons();
    await cancelled;
  });

  it.each([undefined, {}])(
    "creates distinct event subscription IDs without crypto (%j)",
    async (crypto) => {
      vi.stubGlobal("crypto", crypto);
      const manager = new AddonIframeManager();
      const postMessage = vi.fn();
      const runtime = {
        addonId: input.addonId,
        nonce: "nonce-1",
        iframe: { contentWindow: { postMessage } },
        api: { events: { portfolio: { onUpdateStart: vi.fn().mockResolvedValue(vi.fn()) } } },
        subscriptions: new Map(),
      };
      const internals = manager as unknown as {
        dispatchMessage: (runtime: unknown, message: unknown) => Promise<void>;
      };
      for (const requestId of ["first", "second"]) {
        await internals.dispatchMessage(runtime, {
          type: "eventSubscribe",
          method: "events.portfolio.onUpdateStart",
          requestId,
        });
      }
      expect(runtime.subscriptions.size).toBe(2);
      expect(postMessage).toHaveBeenCalledTimes(2);
      expect(postMessage.mock.calls[0][0].result.subscriptionId).not.toBe(
        postMessage.mock.calls[1][0].result.subscriptionId,
      );
    },
  );

  it.each([undefined, {}])(
    "does not bootstrap an addon without secure randomness (%j)",
    async (crypto) => {
      vi.stubGlobal("crypto", crypto);
      const fetchMock = vi.fn();
      vi.stubGlobal("fetch", fetchMock);
      const manager = new AddonIframeManager();
      await expect(manager.startAddon(input)).rejects.toThrow("Secure randomness");
      expect(document.querySelector("iframe")).toBeNull();
      expect(manager.hasRuntime(input.addonId)).toBe(false);
      expect(fetchMock).not.toHaveBeenCalled();
      await manager.stopAllAddons();
    },
  );

  it("awaits resource cleanup after failed boot before starting a replacement", async () => {
    const manager = new AddonIframeManager();
    let releaseCleanup!: () => void;
    const cleanup = new Promise<void>((resolve) => {
      releaseCleanup = resolve;
    });
    const onStopped = vi.fn(() => cleanup);
    const starting = manager.startAddon({ ...input, onStopped });
    const rejected = expect(starting).rejects.toThrow("broken build");
    await vi.waitFor(() => expect(document.querySelector("iframe")).not.toBeNull());
    dispatchFromSandbox(getSandboxFrame(), "loadError", { error: "broken build" });
    await vi.waitFor(() => expect(onStopped).toHaveBeenCalledTimes(1));
    expect(manager.hasRuntime(input.addonId)).toBe(false);

    const replacing = manager.startAddon(input);
    const cancelled = expect(replacing).rejects.toMatchObject({ name: "AddonLoadCancelled" });
    await Promise.resolve();
    expect(document.querySelector("iframe")).toBeNull();
    releaseCleanup();
    await rejected;
    await vi.waitFor(() => expect(document.querySelector("iframe")).not.toBeNull());
    await manager.stopAllAddons();
    await cancelled;
    expect(onStopped).toHaveBeenCalledTimes(1);
  });

  it("releases runtime resources during global teardown", async () => {
    const manager = new AddonIframeManager();
    const onStopped = vi.fn().mockResolvedValue(undefined);
    const starting = manager.startAddon({ ...input, onStopped });
    const cancelled = expect(starting).rejects.toMatchObject({ name: "AddonLoadCancelled" });
    await vi.waitFor(() => expect(document.querySelector("iframe")).not.toBeNull());
    await manager.stopAllAddons();
    await cancelled;
    expect(onStopped).toHaveBeenCalledTimes(1);
  });

  it("passes the addon name and only the approved network hosts to the addon host API", async () => {
    const manager = new AddonIframeManager();
    const starting = manager.startAddon({
      ...input,
      manifest: {
        ...input.manifest,
        network: { allowedHosts: ["a.example", "b.example"], approvedHosts: ["a.example"] },
      },
    });
    const cancelled = expect(starting).rejects.toMatchObject({ name: "AddonLoadCancelled" });
    await vi.waitFor(() => expect(document.querySelector("iframe")).not.toBeNull());
    expect(createAddonHostAPI).toHaveBeenLastCalledWith("test-addon", undefined, {
      addonName: "Test Addon",
      approvedNetworkHosts: ["a.example"],
    });
    await manager.stopAllAddons();
    await cancelled;
  });

  it("lets an addon open external URLs only while it is loaded and not stopping", async () => {
    const manager = new AddonIframeManager();
    const postMessage = vi.fn();
    const openExternal = vi.fn().mockResolvedValue(undefined);
    const runtime: {
      addonId: string;
      api: unknown;
      iframe: unknown;
      isLoaded: boolean;
      nonce: string;
      stopPromise?: Promise<void>;
    } = {
      addonId: input.addonId,
      api: { navigation: { openExternal } },
      iframe: { contentWindow: { postMessage } },
      isLoaded: false,
      nonce: "nonce-1",
    };
    const internals = manager as unknown as {
      dispatchMessage: (runtime: unknown, message: unknown) => Promise<void>;
    };
    const message = {
      type: "api",
      method: "navigation.openExternal",
      args: ["https://auth.provider.example/"],
      requestId: "open",
    };
    const refused = expect.objectContaining({
      ok: false,
      error: expect.stringContaining("only while they are running") as unknown,
    });

    // While loading, as from enable().
    await internals.dispatchMessage(runtime, message);
    expect(openExternal).not.toHaveBeenCalled();
    expect(postMessage).toHaveBeenLastCalledWith(refused, "*");

    runtime.isLoaded = true;
    await internals.dispatchMessage(runtime, message);
    expect(openExternal).toHaveBeenCalledExactlyOnceWith("https://auth.provider.example/");
    expect(postMessage).toHaveBeenLastCalledWith(expect.objectContaining({ ok: true }), "*");

    // While stopping, as a retry from the disable callback after stopRuntime
    // declined the pending request.
    runtime.stopPromise = new Promise<void>(() => undefined);
    await internals.dispatchMessage(runtime, message);
    expect(openExternal).toHaveBeenCalledTimes(1);
    expect(postMessage).toHaveBeenLastCalledWith(refused, "*");
  });

  it("declines a pending link confirmation only for the addon that stops", async () => {
    const unmountDialog = mountAddonExternalUrlConfirmationDialog();
    const otherAddon = requestAddonExternalUrlConfirmation({
      addonId: "other-addon",
      addonName: "Other",
      host: "other.example",
    });
    const manager = new AddonIframeManager();
    const starting = manager.startAddon(input);
    const cancelled = expect(starting).rejects.toMatchObject({ name: "AddonLoadCancelled" });
    await vi.waitFor(() => expect(document.querySelector("iframe")).not.toBeNull());
    await manager.stopAllAddons();
    await cancelled;

    expect(getAddonExternalUrlConfirmation()?.addonId).toBe("other-addon");
    settleAddonExternalUrlConfirmation(false);
    await expect(otherAddon).resolves.toBe(false);

    const second = new AddonIframeManager();
    const restarting = second.startAddon(input);
    const restartCancelled = expect(restarting).rejects.toMatchObject({
      name: "AddonLoadCancelled",
    });
    await vi.waitFor(() => expect(document.querySelector("iframe")).not.toBeNull());
    const ownRequest = requestAddonExternalUrlConfirmation({
      addonId: input.addonId,
      addonName: "Test Addon",
      host: "auth.provider.example",
    });
    await second.stopAllAddons();
    await restartCancelled;

    await expect(ownRequest).resolves.toBe(false);
    expect(getAddonExternalUrlConfirmation()).toBeNull();
    unmountDialog();
  });

  it("lets an addon start a redirect flow only while it is loaded and not stopping", async () => {
    const manager = new AddonIframeManager();
    const postMessage = vi.fn();
    const startRedirectFlow = vi.fn().mockResolvedValue({ state: "s" });
    const runtime: {
      addonId: string;
      api: unknown;
      iframe: unknown;
      isLoaded: boolean;
      nonce: string;
      stopPromise?: Promise<void>;
    } = {
      addonId: input.addonId,
      api: { navigation: { startRedirectFlow } },
      iframe: { contentWindow: { postMessage } },
      isLoaded: false,
      nonce: "nonce-1",
    };
    const internals = manager as unknown as {
      dispatchMessage: (runtime: unknown, message: unknown) => Promise<void>;
    };
    const message = {
      type: "api",
      method: "navigation.startRedirectFlow",
      args: [{ url: "https://auth.provider.example/", state: "state-0123456789abcdef" }],
      requestId: "flow",
    };
    const refused = expect.objectContaining({
      ok: false,
      error: expect.stringContaining("only while they are running") as unknown,
    });

    await internals.dispatchMessage(runtime, message);
    expect(startRedirectFlow).not.toHaveBeenCalled();
    expect(postMessage).toHaveBeenLastCalledWith(refused, "*");

    runtime.isLoaded = true;
    await internals.dispatchMessage(runtime, message);
    expect(startRedirectFlow).toHaveBeenCalledTimes(1);
    expect(postMessage).toHaveBeenLastCalledWith(expect.objectContaining({ ok: true }), "*");

    runtime.stopPromise = new Promise<void>(() => undefined);
    await internals.dispatchMessage(runtime, message);
    expect(startRedirectFlow).toHaveBeenCalledTimes(1);
    expect(postMessage).toHaveBeenLastCalledWith(refused, "*");
  });

  it("cancels a waiting redirect flow only for the addon that stops", async () => {
    const unmountListener = mountAddonRedirectListener();
    const outcomes: Record<string, string> = {};
    const track = (name: string, flow: Promise<unknown>) =>
      flow.then(
        () => (outcomes[name] = "resolved"),
        (error: Error) => (outcomes[name] = error.message),
      );
    void track("other", startAddonRedirectFlow("other-addon", "state-0123456789abcdef", "scope"));
    void track("own", startAddonRedirectFlow(input.addonId, "state-0123456789abcdef", "scope"));

    const manager = new AddonIframeManager();
    const starting = manager.startAddon(input);
    const cancelled = expect(starting).rejects.toMatchObject({ name: "AddonLoadCancelled" });
    await vi.waitFor(() => expect(document.querySelector("iframe")).not.toBeNull());
    await manager.stopAllAddons();
    await cancelled;

    await vi.waitFor(() => expect(outcomes.own).toBe("The sign-in was cancelled"));
    expect(outcomes.other).toBeUndefined();
    unmountListener();
    await vi.waitFor(() => expect(outcomes.other).toBe("The sign-in was cancelled"));
  });

  it("cancels a waiting redirect flow when its addon reloads", async () => {
    const unmountListener = mountAddonRedirectListener();
    const flow = startAddonRedirectFlow(input.addonId, "state-0123456789abcdef", "scope");
    const manager = new AddonIframeManager();
    const internals = manager as unknown as {
      resetRuntimeForReload: (runtime: unknown) => Promise<void>;
    };

    await internals.resetRuntimeForReload({
      addonId: input.addonId,
      isLoaded: true,
      iframe: { style: {} },
      subscriptions: new Map(),
    });

    await expect(flow).rejects.toThrow("The sign-in was cancelled");
    unmountListener();
  });

  it("rejects a stale boot before it can touch the current runtime", async () => {
    const manager = new AddonIframeManager();
    const isCurrent = vi.fn(() => false);

    await expect(manager.startAddon({ ...input, isCurrent })).rejects.toMatchObject({
      name: "AddonLoadCancelled",
    });
    expect(isCurrent).toHaveBeenCalledTimes(1);
  });

  it("passes host localization into the sandbox and broadcasts updates", async () => {
    setAddonLocalizationSnapshot({
      locale: "ja-JP",
      uiLocale: "en",
      direction: "rtl",
      timezone: "Asia/Tokyo",
    });
    const manager = new AddonIframeManager();
    const starting = manager.startAddon(input);
    const cancelled = expect(starting).rejects.toMatchObject({ name: "AddonLoadCancelled" });
    await vi.waitFor(() => expect(document.querySelector("iframe")).not.toBeNull());

    const iframe = getSandboxFrame();
    const bootstrap = new URLSearchParams(iframe.name);
    expect(bootstrap.get("locale")).toBe("ja-JP");
    expect(bootstrap.get("uiLocale")).toBe("en");
    expect(bootstrap.get("direction")).toBe("rtl");
    expect(bootstrap.get("timezone")).toBe("Asia/Tokyo");

    const postMessage = vi.spyOn(iframe.contentWindow!, "postMessage").mockImplementation(() => {});
    setAddonLocalizationSnapshot({ locale: "ko-KR", uiLocale: "fr", timezone: "Asia/Seoul" });

    expect(postMessage).toHaveBeenCalledWith(
      expect.objectContaining({
        localization: { locale: "ko-KR", uiLocale: "fr", timezone: "Asia/Seoul" },
        type: "localizationUpdate",
      }),
      "*",
    );

    const withCurrencyFormats = {
      locale: "ko-KR",
      uiLocale: "fr",
      timezone: "Asia/Seoul",
      currencyFormattingRegions: { INR: "IN", USD: "DE" },
    };
    postMessage.mockClear();
    setAddonLocalizationSnapshot(withCurrencyFormats);
    expect(postMessage).toHaveBeenCalledWith(
      expect.objectContaining({ localization: withCurrencyFormats, type: "localizationUpdate" }),
      "*",
    );

    // Settings refetches may rebuild the same map in a different insertion order.
    postMessage.mockClear();
    setAddonLocalizationSnapshot({
      ...withCurrencyFormats,
      currencyFormattingRegions: { USD: "DE", INR: "IN" },
    });
    expect(postMessage).not.toHaveBeenCalled();

    const changedCurrencyFormats = {
      ...withCurrencyFormats,
      currencyFormattingRegions: { USD: "US", INR: "IN" },
    };
    setAddonLocalizationSnapshot(changedCurrencyFormats);
    expect(postMessage).toHaveBeenCalledWith(
      expect.objectContaining({ localization: changedCurrencyFormats, type: "localizationUpdate" }),
      "*",
    );

    // A direction switch alone reaches the sandbox, so addons mirror with the host.
    postMessage.mockClear();
    setAddonLocalizationSnapshot({ ...changedCurrencyFormats, direction: "ltr" });
    expect(postMessage).toHaveBeenCalledWith(
      expect.objectContaining({
        localization: { ...changedCurrencyFormats, direction: "ltr" },
        type: "localizationUpdate",
      }),
      "*",
    );

    await manager.stopAllAddons();
    await cancelled;
  });

  it("broadcasts a theme update when the gain and loss colours change", async () => {
    const manager = new AddonIframeManager();
    const starting = manager.startAddon(input);
    const cancelled = expect(starting).rejects.toMatchObject({ name: "AddonLoadCancelled" });
    await vi.waitFor(() => expect(document.querySelector("iframe")).not.toBeNull());

    const iframe = getSandboxFrame();
    const postMessage = vi.spyOn(iframe.contentWindow!, "postMessage").mockImplementation(() => {});
    document.documentElement.setAttribute("data-gain-colors", "red-up");

    await vi.waitFor(() =>
      expect(postMessage).toHaveBeenCalledWith(
        expect.objectContaining({
          theme: expect.objectContaining({ gainColors: "red-up" }),
          type: "themeUpdate",
        }),
        "*",
      ),
    );

    document.documentElement.removeAttribute("data-gain-colors");
    await manager.stopAllAddons();
    await cancelled;
  });

  it("allows a longer bootstrap window before applying the execution timeout", async () => {
    vi.useFakeTimers();
    const manager = new AddonIframeManager();
    const starting = manager.startAddon(input);
    const rejection = expect(starting).rejects.toThrow(
      "Timed out loading addon 'test-addon' during loading sandbox document",
    );
    await vi.advanceTimersByTimeAsync(0);

    expect(getSandboxFrame()).toBeDefined();
    await vi.advanceTimersByTimeAsync(10_001);
    expect(getSandboxFrame()).toBeDefined();

    await vi.advanceTimersByTimeAsync(19_999);
    await rejection;
  });

  it("starts the shorter execution timeout after the sandbox runtime is ready", async () => {
    vi.useFakeTimers();
    vi.stubGlobal("fetch", successfulRuntimeFetch());
    const manager = new AddonIframeManager();
    const starting = manager.startAddon(input);
    const rejection = expect(starting).rejects.toThrow(
      "Timed out loading addon 'test-addon' during host sent addon code",
    );
    await vi.advanceTimersByTimeAsync(0);
    const iframe = getSandboxFrame();
    vi.spyOn(iframe.contentWindow!, "postMessage").mockImplementation(() => {});

    dispatchFromSandbox(iframe, "bootstrapReady");
    await vi.advanceTimersByTimeAsync(0);
    dispatchFromSandbox(iframe, "ready", { runtimeProtocolVersion: 1 });
    await vi.advanceTimersByTimeAsync(0);

    await vi.advanceTimersByTimeAsync(10_000);
    await rejection;
  });

  it("checks the generation again after awaiting runtime teardown", async () => {
    const manager = new AddonIframeManager();
    const isCurrent = vi.fn().mockReturnValueOnce(true).mockReturnValue(false);

    await expect(manager.startAddon({ ...input, isCurrent })).rejects.toMatchObject({
      name: "AddonLoadCancelled",
    });
    expect(isCurrent).toHaveBeenCalledTimes(2);
  });

  it("tracks visual viewport changes while iframe layout updates are active", () => {
    const visualViewport = new EventTarget();
    const addEventListener = vi.spyOn(visualViewport, "addEventListener");
    const removeEventListener = vi.spyOn(visualViewport, "removeEventListener");
    const requestFrame = vi.spyOn(window, "requestAnimationFrame").mockReturnValue(1);
    vi.stubGlobal("visualViewport", visualViewport);

    const manager = new AddonIframeManager();
    const internals = manager as unknown as {
      ensureLayoutListener: () => void;
      stopLayoutListenerIfIdle: () => void;
    };
    internals.ensureLayoutListener();

    expect(addEventListener).toHaveBeenCalledWith("resize", expect.any(Function));
    expect(addEventListener).toHaveBeenCalledWith("scroll", expect.any(Function));

    visualViewport.dispatchEvent(new Event("resize"));
    expect(requestFrame).toHaveBeenCalledTimes(1);

    internals.stopLayoutListenerIfIdle();
    expect(removeEventListener).toHaveBeenCalledWith("resize", expect.any(Function));
    expect(removeEventListener).toHaveBeenCalledWith("scroll", expect.any(Function));
  });

  it("hides stale warm content when the next route render fails", () => {
    const manager = new AddonIframeManager();
    const routeStatusListener = vi.fn();
    const iframeStyle = {
      height: "600px",
      pointerEvents: "auto",
      visibility: "visible",
      width: "800px",
    };
    const runtime = {
      activeRoute: {
        location: { hash: "", params: {}, pathname: "/addons/test-addon/next", search: "" },
        routeId: "next",
      },
      activeRouteRequestId: "request-1",
      addonId: "test-addon",
      iframe: { style: iframeStyle },
      lastRenderedRouteKey: "previous-route",
      routeStatusListeners: new Set([routeStatusListener]),
    };

    const internals = manager as unknown as {
      handleRouteRenderError: (runtime: unknown, message: unknown) => void;
    };
    internals.handleRouteRenderError(runtime, {
      error: "Route component failed",
      requestId: "request-1",
    });

    expect(runtime.lastRenderedRouteKey).toBeUndefined();
    expect(iframeStyle).toMatchObject({
      height: "0",
      pointerEvents: "none",
      visibility: "hidden",
      width: "0",
    });
    expect(routeStatusListener).toHaveBeenCalledWith(
      expect.objectContaining({ error: "Route component failed", status: "error" }),
    );
  });

  it("loads runtime Blobs before sending addon code and requires protocol version 1", async () => {
    const fetchMock = successfulRuntimeFetch();
    vi.stubGlobal("fetch", fetchMock);
    const manager = new AddonIframeManager();
    const starting = manager.startAddon(input);
    await vi.waitFor(() => expect(document.querySelector("iframe")).not.toBeNull());
    const iframe = getSandboxFrame();
    const postMessage = vi.spyOn(iframe.contentWindow!, "postMessage").mockImplementation(() => {});
    expect(iframe.getAttribute("src")).toBeNull();
    expect(iframe.srcdoc).toContain('id="addon-root"');
    expect(new URLSearchParams(iframe.name).get("hostBaseUrl")).toBeTruthy();

    dispatchFromSandbox(iframe, "bootstrapReady");
    await vi.waitFor(() =>
      expect(postMessage).toHaveBeenCalledWith(
        expect.objectContaining({
          protocolVersion: 1,
          script: expect.any(Blob),
          stylesheet: expect.any(Blob),
          type: "loadRuntime",
        }),
        "*",
      ),
    );
    expect(fetchMock).toHaveBeenCalledTimes(2);

    dispatchFromSandbox(iframe, "ready", { runtimeProtocolVersion: 1 });
    await vi.waitFor(() =>
      expect(postMessage).toHaveBeenCalledWith(
        expect.objectContaining({ code: input.code, type: "loadAddon" }),
        "*",
      ),
    );
    dispatchFromSandbox(iframe, "loaded");
    await expect(starting).resolves.toBeDefined();
    await manager.stopAllAddons();

    const postedTypes = postMessage.mock.calls.map(([message]) => message.type);
    expect(postedTypes.indexOf("loadRuntime")).toBeLessThan(postedTypes.indexOf("loadAddon"));
  });

  it("loads and disables a legacy 3.6 addon without packaged assets", async () => {
    vi.stubGlobal("fetch", successfulRuntimeFetch());
    const manager = new AddonIframeManager();
    const legacyInput = {
      ...input,
      manifest: {
        ...input.manifest,
        minWealthfolioVersion: "3.6.2",
        sdkVersion: "3.6.2",
      },
    };
    const starting = manager.startAddon(legacyInput);
    await vi.waitFor(() => expect(document.querySelector("iframe")).not.toBeNull());
    const iframe = getSandboxFrame();
    const postMessage = vi.spyOn(iframe.contentWindow!, "postMessage").mockImplementation(() => {});

    dispatchFromSandbox(iframe, "bootstrapReady");
    await vi.waitFor(() =>
      expect(postMessage).toHaveBeenCalledWith(
        expect.objectContaining({ type: "loadRuntime" }),
        "*",
      ),
    );
    dispatchFromSandbox(iframe, "ready", { runtimeProtocolVersion: 1 });
    await vi.waitFor(() =>
      expect(postMessage).toHaveBeenCalledWith(
        expect.objectContaining({ assets: [], code: input.code, type: "loadAddon" }),
        "*",
      ),
    );
    dispatchFromSandbox(iframe, "loaded");
    const handle = await starting;

    const disabling = handle.disable();
    await vi.waitFor(() =>
      expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: "disable" }), "*"),
    );
    dispatchFromSandbox(iframe, "disabled");
    await disabling;
    expect(document.querySelector("iframe")).toBeNull();
  });

  it("loads only registered packaged assets by opaque id", async () => {
    vi.stubGlobal("fetch", successfulRuntimeFetch());
    vi.mocked(loadAddonAsset).mockResolvedValue(
      new Blob([new Uint8Array([1, 2, 3])], { type: "image/png" }),
    );
    const manager = new AddonIframeManager();
    const starting = manager.startAddon({
      ...input,
      assets: [
        {
          id: "opaque-asset-id",
          mimeType: "image/png",
          path: "assets/logo.png",
          size: 3,
        },
      ],
    });
    await vi.waitFor(() => expect(document.querySelector("iframe")).not.toBeNull());
    const iframe = getSandboxFrame();
    const postMessage = vi.spyOn(iframe.contentWindow!, "postMessage").mockImplementation(() => {});

    dispatchFromSandbox(iframe, "bootstrapReady");
    await vi.waitFor(() =>
      expect(postMessage).toHaveBeenCalledWith(
        expect.objectContaining({ type: "loadRuntime" }),
        "*",
      ),
    );
    dispatchFromSandbox(iframe, "ready", { runtimeProtocolVersion: 1 });
    await vi.waitFor(() =>
      expect(postMessage).toHaveBeenCalledWith(
        expect.objectContaining({
          assets: [expect.objectContaining({ id: "opaque-asset-id" })],
          type: "loadAddon",
        }),
        "*",
      ),
    );
    dispatchFromSandbox(iframe, "loaded");
    await starting;

    dispatchFromSandbox(iframe, "addonAssetRequest", {
      assetId: "opaque-asset-id",
      requestId: "asset-request",
    });
    dispatchFromSandbox(iframe, "addonAssetRequest", {
      assetId: "opaque-asset-id",
      requestId: "second-asset-request",
    });
    await vi.waitFor(() =>
      expect(postMessage).toHaveBeenCalledWith(
        expect.objectContaining({
          ok: true,
          requestId: "asset-request",
          result: expect.any(Blob),
          type: "rpcResponse",
        }),
        "*",
      ),
    );
    await vi.waitFor(() =>
      expect(postMessage).toHaveBeenCalledWith(
        expect.objectContaining({
          ok: true,
          requestId: "second-asset-request",
          result: expect.any(Blob),
          type: "rpcResponse",
        }),
        "*",
      ),
    );
    expect(loadAddonAsset).toHaveBeenCalledWith("test-addon", "opaque-asset-id", "image/png");

    dispatchFromSandbox(iframe, "addonAssetRequest", {
      assetId: "unregistered-id",
      requestId: "invalid-asset-request",
    });
    await vi.waitFor(() =>
      expect(postMessage).toHaveBeenCalledWith(
        expect.objectContaining({
          ok: false,
          requestId: "invalid-asset-request",
          type: "rpcResponse",
        }),
        "*",
      ),
    );
    expect(loadAddonAsset).toHaveBeenCalledTimes(1);
  });

  it("posts the same cached Blob instances to simultaneous addon frames", async () => {
    const fetchMock = successfulRuntimeFetch();
    vi.stubGlobal("fetch", fetchMock);
    const manager = new AddonIframeManager();
    const firstStart = manager.startAddon(input);
    const secondInput = {
      ...input,
      addonId: "second-addon",
      manifest: { ...input.manifest, id: "second-addon", name: "Second Addon" },
    };
    const secondStart = manager.startAddon(secondInput);
    await vi.waitFor(() => expect(document.querySelectorAll("iframe")).toHaveLength(2));
    const firstFrame = getSandboxFrame();
    const secondFrame = getSandboxFrame(secondInput.addonId);
    const firstPost = vi
      .spyOn(firstFrame.contentWindow!, "postMessage")
      .mockImplementation(() => {});
    const secondPost = vi
      .spyOn(secondFrame.contentWindow!, "postMessage")
      .mockImplementation(() => {});

    dispatchFromSandbox(firstFrame, "bootstrapReady");
    dispatchFromSandbox(secondFrame, "bootstrapReady");
    await vi.waitFor(() => {
      expect(firstPost).toHaveBeenCalledWith(expect.objectContaining({ type: "loadRuntime" }), "*");
      expect(secondPost).toHaveBeenCalledWith(
        expect.objectContaining({ type: "loadRuntime" }),
        "*",
      );
    });

    const firstPayload = firstPost.mock.calls.find(
      ([message]) => message.type === "loadRuntime",
    )?.[0];
    const secondPayload = secondPost.mock.calls.find(
      ([message]) => message.type === "loadRuntime",
    )?.[0];
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(firstPayload?.script).toBe(secondPayload?.script);
    expect(firstPayload?.stylesheet).toBe(secondPayload?.stylesheet);

    await manager.stopAllAddons();
    await expect(firstStart).rejects.toMatchObject({ name: "AddonLoadCancelled" });
    await expect(secondStart).rejects.toMatchObject({ name: "AddonLoadCancelled" });
  });

  it("rejects an incompatible runtime protocol and tears down the iframe", async () => {
    vi.stubGlobal("fetch", successfulRuntimeFetch());
    const manager = new AddonIframeManager();
    const starting = manager.startAddon(input);
    await vi.waitFor(() => expect(document.querySelector("iframe")).not.toBeNull());
    const iframe = getSandboxFrame();
    vi.spyOn(iframe.contentWindow!, "postMessage").mockImplementation(() => {});

    dispatchFromSandbox(iframe, "bootstrapReady");
    await Promise.resolve();
    dispatchFromSandbox(iframe, "ready", { runtimeProtocolVersion: 2 });

    await expect(starting).rejects.toThrow("expected 1, received 2");
    await vi.waitFor(() => expect(document.querySelector("iframe")).toBeNull());
  });

  it("ignores bootstrap messages with a wrong nonce or source", async () => {
    const fetchMock = successfulRuntimeFetch();
    vi.stubGlobal("fetch", fetchMock);
    const manager = new AddonIframeManager();
    const starting = manager.startAddon(input);
    await vi.waitFor(() => expect(document.querySelector("iframe")).not.toBeNull());
    const iframe = getSandboxFrame();
    const postMessage = vi.spyOn(iframe.contentWindow!, "postMessage").mockImplementation(() => {});

    window.dispatchEvent(
      new MessageEvent("message", {
        data: { addonId: input.addonId, channel: CHANNEL, nonce: "wrong", type: "bootstrapReady" },
        source: iframe.contentWindow,
      }),
    );
    dispatchFromSandbox(iframe, "bootstrapReady", {}, window);
    await Promise.resolve();

    expect(fetchMock).not.toHaveBeenCalled();
    expect(postMessage).not.toHaveBeenCalled();
    await manager.stopAllAddons();
    await expect(starting).rejects.toMatchObject({ name: "AddonLoadCancelled" });
  });

  it("fails immediately when the shared runtime is unavailable", async () => {
    vi.stubGlobal("fetch", vi.fn().mockRejectedValue(new Error("offline")));
    const manager = new AddonIframeManager();
    const starting = manager.startAddon(input);
    await vi.waitFor(() => expect(document.querySelector("iframe")).not.toBeNull());
    const iframe = getSandboxFrame();
    vi.spyOn(iframe.contentWindow!, "postMessage").mockImplementation(() => {});

    dispatchFromSandbox(iframe, "bootstrapReady");

    await expect(starting).rejects.toThrow("Sandbox runtime unavailable");
    await vi.waitFor(() => expect(document.querySelector("iframe")).toBeNull());
  });

  it("surfaces phase-specific bootstrap errors and removes the runtime", async () => {
    const manager = new AddonIframeManager();
    const starting = manager.startAddon(input);
    await vi.waitFor(() => expect(document.querySelector("iframe")).not.toBeNull());
    const iframe = getSandboxFrame();
    vi.spyOn(iframe.contentWindow!, "postMessage").mockImplementation(() => {});

    dispatchFromSandbox(iframe, "loadError", {
      error: "Sandbox runtime stylesheet failed to load",
      phase: "loading runtime stylesheet",
    });

    await expect(starting).rejects.toThrow(
      "Sandbox failed during loading runtime stylesheet: Sandbox runtime stylesheet failed to load",
    );
    await vi.waitFor(() => expect(document.querySelector("iframe")).toBeNull());
  });

  it.each([
    [
      "getReport",
      "spending",
      "getSpendingReport",
      { baseCurrency: "CAD", current: { outflow: 120 } },
    ],
    [
      "searchCashActivities",
      "activities",
      "searchCashActivities",
      { baseCurrency: "CAD", items: [], totalCount: 0 },
    ],
  ] as const)(
    "enforces %s permissions through iframe RPC",
    async (method, category, internalMethod, result) => {
      const manager = new AddonIframeManager();
      const postMessage = vi.fn();
      const backend = vi.fn().mockResolvedValue(result);
      const internalAPI = { [internalMethod]: backend } as unknown as InternalHostAPI;
      const permissions = [
        {
          category: "spending",
          purpose: "Categorize transactions",
          functions: [{ name: "getRules", isDeclared: true, isDetected: false }],
        },
      ];
      const runtime = {
        addonId: input.addonId,
        api: createSDKHostAPIBridge(
          internalAPI,
          input.addonId,
          createPermissionGuard(input.addonId, permissions),
        ),
        iframe: { contentWindow: { postMessage } },
        nonce: "nonce-1",
      };
      const internals = manager as unknown as {
        dispatchMessage: (runtime: unknown, message: unknown) => Promise<void>;
      };
      const request = { startDate: "2026-01-01T00:00:00Z", endDate: "2026-01-31T23:59:59Z" };
      const message = {
        type: "api",
        args: [request],
        method: `spending.${method}`,
        requestId: "spending-read",
      };

      await internals.dispatchMessage(runtime, message);
      expect(backend).not.toHaveBeenCalled();
      expect(postMessage).toHaveBeenCalledWith(
        expect.objectContaining({
          type: "rpcResponse",
          requestId: message.requestId,
          ok: false,
          error: expect.stringContaining(`is not allowed to call ${category}.${method}`) as unknown,
        }),
        "*",
      );

      runtime.api = createSDKHostAPIBridge(
        internalAPI,
        input.addonId,
        createPermissionGuard(input.addonId, [
          {
            category,
            purpose: "Read spending",
            functions: [{ name: method, isDeclared: true, isDetected: false }],
          },
        ]),
      );
      postMessage.mockClear();
      await internals.dispatchMessage(runtime, message);
      expect(backend).toHaveBeenCalledExactlyOnceWith(request);
      expect(postMessage).toHaveBeenCalledWith(
        expect.objectContaining({
          type: "rpcResponse",
          requestId: message.requestId,
          ok: true,
          result,
        }),
        "*",
      );
    },
  );

  it.each(["assignCategory", "unassignCategory", "setEvent", "upsertBudgetTarget"])(
    "dispatches explicitly permitted spending.%s calls through the sandbox allowlist",
    async (method) => {
      const manager = new AddonIframeManager();
      const postMessage = vi.fn();
      const invoke = vi.fn().mockResolvedValue({ saved: true });
      const runtime = {
        addonId: input.addonId,
        api: { spending: { [method]: invoke } },
        iframe: { contentWindow: { postMessage } },
        nonce: "nonce-1",
      };
      const internals = manager as unknown as {
        dispatchMessage: (runtime: unknown, message: unknown) => Promise<void>;
      };
      await internals.dispatchMessage(runtime, {
        type: "api",
        method: `spending.${method}`,
        args: ["activity", null],
        requestId: "write",
      });
      expect(invoke).toHaveBeenCalledExactlyOnceWith("activity", null);
      expect(postMessage).toHaveBeenCalledWith(
        expect.objectContaining({ ok: true, result: { saved: true } }),
        "*",
      );
    },
  );

  it("whitelists the transfer pairing methods for addon API calls", async () => {
    const manager = new AddonIframeManager();
    const postMessage = vi.fn();
    const transferMethods = {
      getTransferPair: vi.fn().mockResolvedValue({}),
      findTransferMatchCandidates: vi.fn().mockResolvedValue([]),
      saveTransferPair: vi.fn().mockResolvedValue({}),
      linkTransfer: vi.fn().mockResolvedValue([{}, {}]),
      unlinkTransfer: vi.fn().mockResolvedValue([{}, {}]),
    };
    const runtime = {
      addonId: "test-addon",
      api: { activities: transferMethods },
      iframe: { contentWindow: { postMessage } },
      nonce: "nonce-1",
    };

    const internals = manager as unknown as {
      handleApiCall: (runtime: unknown, message: unknown) => Promise<void>;
    };

    for (const method of Object.keys(transferMethods)) {
      postMessage.mockClear();
      await internals.handleApiCall(runtime, {
        args: [],
        method: `activities.${method}`,
        requestId: `request-${method}`,
      });

      expect(postMessage).toHaveBeenCalledWith(
        expect.objectContaining({ ok: true, requestId: `request-${method}` }),
        "*",
      );
    }
  });
});

describe("AddonIframeManager dialog backdrop", () => {
  const routeLocation = { hash: "", params: {}, pathname: "/addons/test-addon", search: "" };
  const frameBox = { height: 600, left: 240, top: 48, width: 800 };

  beforeEach(() => {
    resetAddonSandboxRuntimeAssetsForTest();
    vi.stubGlobal("fetch", successfulRuntimeFetch());
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        disconnect() {}
      },
    );
  });

  afterEach(() => {
    document.getElementById("addon-sandbox-parking")?.remove();
    document.body.replaceChildren();
    vi.unstubAllGlobals();
  });

  function createRouteContainer() {
    const container = document.createElement("div");
    vi.spyOn(container, "getBoundingClientRect").mockReturnValue({
      ...frameBox,
      bottom: frameBox.top + frameBox.height,
      right: frameBox.left + frameBox.width,
      x: frameBox.left,
      y: frameBox.top,
      toJSON: () => ({}),
    });
    document.body.appendChild(container);
    return container;
  }

  // Boots a runtime, shows its route in a container and acknowledges the render.
  async function startShownAddon(manager: AddonIframeManager) {
    const starting = manager.startAddon(input);
    await vi.waitFor(() => expect(document.querySelector("iframe")).not.toBeNull());
    const iframe = getSandboxFrame();
    const postMessage = vi.spyOn(iframe.contentWindow!, "postMessage").mockImplementation(() => {});
    dispatchFromSandbox(iframe, "bootstrapReady");
    await vi.waitFor(() =>
      expect(postMessage).toHaveBeenCalledWith(
        expect.objectContaining({ type: "loadRuntime" }),
        "*",
      ),
    );
    dispatchFromSandbox(iframe, "ready", { runtimeProtocolVersion: 1 });
    await vi.waitFor(() =>
      expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: "loadAddon" }), "*"),
    );
    dispatchFromSandbox(iframe, "loaded");
    await starting;

    const container = createRouteContainer();
    manager.attachRoute(input.addonId, container);
    manager.updateRoute(input.addonId, "main", routeLocation);
    await vi.waitFor(() =>
      expect(postMessage).toHaveBeenCalledWith(
        expect.objectContaining({ type: "renderRoute" }),
        "*",
      ),
    );
    const renderRequest = postMessage.mock.calls
      .map(([message]) => message as { type?: string; requestId?: string })
      .find((message) => message.type === "renderRoute");
    dispatchFromSandbox(iframe, "routeRendered", { requestId: renderRequest?.requestId });
    await vi.waitFor(() => expect(iframe.style.visibility).toBe("visible"));
    return { container, iframe, postMessage };
  }

  async function openDialog(iframe: HTMLIFrameElement, manager: AddonIframeManager) {
    dispatchFromSandbox(iframe, "dialogState", { open: true });
    await vi.waitFor(() => expect(manager.getDialogBackdrop(input.addonId)).not.toBeNull());
  }

  it("dims around the shown frame while the sandbox reports an open dialog", async () => {
    const manager = new AddonIframeManager();
    const listener = vi.fn();
    manager.subscribeDialogBackdrop(listener);
    const { iframe } = await startShownAddon(manager);
    expect(manager.getDialogBackdrop(input.addonId)).toBeNull();

    await openDialog(iframe, manager);
    expect(manager.getDialogBackdrop(input.addonId)).toEqual(frameBox);
    expect(listener).toHaveBeenCalled();
    // Snapshots stay one object while nothing changes (useSyncExternalStore).
    expect(manager.getDialogBackdrop(input.addonId)).toBe(manager.getDialogBackdrop(input.addonId));

    dispatchFromSandbox(iframe, "dialogState", { open: false });
    await vi.waitFor(() => expect(manager.getDialogBackdrop(input.addonId)).toBeNull());
    await manager.stopAllAddons();
  });

  it.each([
    ["a string", { open: "true" }],
    ["a number", { open: 1 }],
    ["null", { open: null }],
    ["no flag", {}],
  ])("ignores a dialog state carrying %s", async (_label, payload) => {
    const manager = new AddonIframeManager();
    const { iframe } = await startShownAddon(manager);

    dispatchFromSandbox(iframe, "dialogState", payload);
    await Promise.resolve();
    await Promise.resolve();

    expect(manager.getDialogBackdrop(input.addonId)).toBeNull();
    await manager.stopAllAddons();
  });

  it("ignores a dialog state with a wrong nonce or from another window", async () => {
    const manager = new AddonIframeManager();
    const { iframe } = await startShownAddon(manager);

    dispatchFromSandbox(iframe, "dialogState", { open: true }, window);
    window.dispatchEvent(
      new MessageEvent("message", {
        data: {
          addonId: input.addonId,
          channel: CHANNEL,
          nonce: "wrong-nonce",
          open: true,
          type: "dialogState",
        },
        source: iframe.contentWindow,
      }),
    );
    await Promise.resolve();
    await Promise.resolve();

    expect(manager.getDialogBackdrop(input.addonId)).toBeNull();
    await manager.stopAllAddons();
  });

  it("stops dimming when the host navigates away from a dialog that never closes", async () => {
    const manager = new AddonIframeManager();
    const { container, iframe } = await startShownAddon(manager);
    await openDialog(iframe, manager);

    // The addon never reports the dialog closed; leaving the route is enough.
    manager.detachRoute(input.addonId, container);
    expect(manager.getDialogBackdrop(input.addonId)).toBeNull();

    // While its route is not shown, the addon cannot dim the host.
    dispatchFromSandbox(iframe, "dialogState", { open: false });
    dispatchFromSandbox(iframe, "dialogState", { open: true });
    await Promise.resolve();
    await Promise.resolve();
    expect(manager.getDialogBackdrop(input.addonId)).toBeNull();
    await manager.stopAllAddons();
  });

  it("lets a click on the veil drop it for good while the route stays shown", async () => {
    const manager = new AddonIframeManager();
    const { container, iframe, postMessage } = await startShownAddon(manager);
    await openDialog(iframe, manager);
    postMessage.mockClear();

    manager.dismissDialogBackdrop(input.addonId);
    expect(manager.getDialogBackdrop(input.addonId)).toBeNull();
    // The addon's dialog is left alone.
    expect(postMessage).not.toHaveBeenCalled();

    // Reporting the dialog closed and reopened cannot raise the veil again.
    dispatchFromSandbox(iframe, "dialogState", { open: false });
    dispatchFromSandbox(iframe, "dialogState", { open: true });
    await Promise.resolve();
    await Promise.resolve();
    expect(manager.getDialogBackdrop(input.addonId)).toBeNull();

    // A later visit to the route dims again while the dialog is still open.
    manager.detachRoute(input.addonId, container);
    manager.attachRoute(input.addonId, container);
    expect(manager.getDialogBackdrop(input.addonId)).toEqual(frameBox);
    await manager.stopAllAddons();
  });

  it("stops dimming as soon as the addon starts stopping", async () => {
    const manager = new AddonIframeManager();
    const { iframe } = await startShownAddon(manager);
    await openDialog(iframe, manager);

    // The disable acknowledgement is never sent, so teardown waits out its timeout.
    const stopping = manager.stopAddon(input.addonId);
    expect(manager.getDialogBackdrop(input.addonId)).toBeNull();
    dispatchFromSandbox(iframe, "dialogState", { open: false });
    dispatchFromSandbox(iframe, "dialogState", { open: true });
    await Promise.resolve();
    await Promise.resolve();
    expect(manager.getDialogBackdrop(input.addonId)).toBeNull();
    await stopping;
  });

  it("stops dimming when the addon crashes while loading again", async () => {
    const manager = new AddonIframeManager();
    const { iframe } = await startShownAddon(manager);
    await openDialog(iframe, manager);

    dispatchFromSandbox(iframe, "loadError", { error: "broken build" });
    await vi.waitFor(() => expect(manager.hasRuntime(input.addonId)).toBe(false));
    expect(manager.getDialogBackdrop(input.addonId)).toBeNull();
  });

  it("stops dimming when the sandbox reloads, also once the route shows again", async () => {
    const manager = new AddonIframeManager();
    const { iframe, postMessage } = await startShownAddon(manager);
    await openDialog(iframe, manager);

    postMessage.mockClear();
    dispatchFromSandbox(iframe, "ready", { runtimeProtocolVersion: 1 });
    await vi.waitFor(() => expect(manager.getDialogBackdrop(input.addonId)).toBeNull());

    // The reloaded document has no dialog open: showing the route again must
    // not bring back the backdrop of the document it replaced.
    await vi.waitFor(() =>
      expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: "loadAddon" }), "*"),
    );
    dispatchFromSandbox(iframe, "loaded");
    await vi.waitFor(() =>
      expect(postMessage).toHaveBeenCalledWith(
        expect.objectContaining({ type: "renderRoute" }),
        "*",
      ),
    );
    const requestId = postMessage.mock.calls
      .map(([message]) => message as { type?: string; requestId?: string })
      .find((message) => message.type === "renderRoute")?.requestId;
    dispatchFromSandbox(iframe, "routeRendered", { requestId });
    await vi.waitFor(() => expect(iframe.style.visibility).toBe("visible"));
    expect(manager.getDialogBackdrop(input.addonId)).toBeNull();
    await manager.stopAllAddons();
  });

  it("stops dimming when the shown route fails to render", async () => {
    const manager = new AddonIframeManager();
    const { iframe, postMessage } = await startShownAddon(manager);
    await openDialog(iframe, manager);

    postMessage.mockClear();
    manager.updateRoute(input.addonId, "other", { ...routeLocation, pathname: "/addons/x" });
    await vi.waitFor(() =>
      expect(postMessage).toHaveBeenCalledWith(
        expect.objectContaining({ type: "renderRoute" }),
        "*",
      ),
    );
    const requestId = (postMessage.mock.calls[0][0] as { requestId?: string }).requestId;
    dispatchFromSandbox(iframe, "routeRenderError", { error: "boom", requestId });

    await vi.waitFor(() => expect(manager.getDialogBackdrop(input.addonId)).toBeNull());

    // Retrying renders cold behind the skeleton: the frame is laid out but
    // hidden, so the host must not dim around it yet.
    manager.retryRoute(input.addonId);
    expect(iframe.style.visibility).toBe("hidden");
    expect(manager.getDialogBackdrop(input.addonId)).toBeNull();
    await manager.stopAllAddons();
  });
});

describe("ALLOWED_API_METHODS", () => {
  // `events.*` is brokered through the separate three-level ALLOWED_EVENT_METHODS
  // set and exercised elsewhere — not a gap in this one.
  const EXCLUDED_NAMESPACES = new Set(["events"]);
  // `query.getClient` intentionally never crosses the iframe bridge: it would
  // hand a live QueryClient instance across the sandbox boundary. The bridge
  // implementation throws for it instead of forwarding a call.
  const EXCLUDED_METHODS = new Set(["query.getClient"]);

  it("covers every method the SDK host API bridge actually exposes", () => {
    // No guard is passed, so guardNamespace short-circuits and returns each
    // namespace's methods unwrapped — this only needs to walk the shape of
    // the bridge, never call into `internalAPI`.
    const sdkAPI = createSDKHostAPIBridge({} as InternalHostAPI, "test-addon");

    const missing: string[] = [];
    for (const [namespace, api] of Object.entries(sdkAPI)) {
      if (EXCLUDED_NAMESPACES.has(namespace)) continue;
      if (typeof api !== "object" || api === null) continue;
      for (const fn of Object.keys(api)) {
        const method = `${namespace}.${fn}`;
        if (EXCLUDED_METHODS.has(method)) continue;
        if (!ALLOWED_API_METHODS.has(method)) missing.push(method);
      }
    }

    expect(missing).toEqual([]);
  });
});
