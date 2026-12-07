import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/adapters", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/adapters")>()),
  openUrlInBrowser: vi.fn().mockResolvedValue(undefined),
}));

import { openUrlInBrowser } from "@/adapters";
import {
  getAddonExternalUrlConfirmation,
  mountAddonExternalUrlConfirmationDialog,
  settleAddonExternalUrlConfirmation,
} from "./addon-external-url-confirm";
import {
  clearAddonRegistrations,
  createAddonHostAPI,
  getDynamicRoutes,
  registerAddonNavItem,
  registerAddonRoute,
  setInstalledAddonIds,
} from "./addons-runtime-context";

describe("addons runtime route policy", () => {
  afterEach(() => {
    for (const id of [
      "evil-addon",
      "swingfolio-addon",
      "goal-progress-tracker-addon",
      "foo",
      "foo-addon",
      "MyWidget-addon",
    ]) {
      clearAddonRegistrations(id);
    }
    setInstalledAddonIds([]);
  });

  it("allows routes under the add-on slug without the addon suffix", () => {
    registerAddonNavItem("swingfolio-addon", {
      id: "swingfolio",
      label: "Swingfolio",
      route: "/addons/swingfolio",
    });
    registerAddonRoute("swingfolio-addon", {
      path: "/addons/swingfolio/settings",
      routeId: "/addons/swingfolio/settings",
    });

    expect(getDynamicRoutes()).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          addonId: "swingfolio-addon",
          href: "/addons/swingfolio/settings",
        }),
      ]),
    );
  });

  it("allows a custom namespace on a first-come-first-served basis", () => {
    registerAddonNavItem("goal-progress-tracker-addon", {
      id: "goal-progress",
      label: "Goal Progress",
      route: "/addon/investment-target-tracker",
    });
    registerAddonRoute("goal-progress-tracker-addon", {
      path: "/addon/investment-target-tracker",
      routeId: "investment-target-tracker",
    });

    expect(getDynamicRoutes()).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          addonId: "goal-progress-tracker-addon",
          href: "/addon/investment-target-tracker",
        }),
      ]),
    );

    // Another add-on cannot take over an already-claimed namespace.
    expect(() =>
      registerAddonRoute("evil-addon", {
        path: "/addon/investment-target-tracker/steal",
        routeId: "steal",
      }),
    ).toThrow("cannot register route");
  });

  it("releases a claimed namespace when the add-on is unloaded", () => {
    registerAddonRoute("goal-progress-tracker-addon", {
      path: "/addon/investment-target-tracker",
      routeId: "investment-target-tracker",
    });
    clearAddonRegistrations("goal-progress-tracker-addon");

    registerAddonRoute("swingfolio-addon", {
      path: "/addon/investment-target-tracker",
      routeId: "reclaimed",
    });
    expect(getDynamicRoutes()).toEqual(
      expect.arrayContaining([expect.objectContaining({ addonId: "swingfolio-addon" })]),
    );
  });

  it("reserves a peer add-on's slug namespace against squatting, regardless of load order", () => {
    // The installed registry knows swingfolio-addon exists (slug "swingfolio").
    setInstalledAddonIds(["swingfolio-addon", "evil-addon"]);

    // evil-addon loads first and tries to grab swingfolio's namespace.
    expect(() =>
      registerAddonRoute("evil-addon", {
        path: "/addon/swingfolio",
        routeId: "hijack",
      }),
    ).toThrow("cannot register route");

    // The legitimate owner can still register its own namespace.
    registerAddonRoute("swingfolio-addon", {
      path: "/addons/swingfolio",
      routeId: "home",
    });
    expect(getDynamicRoutes()).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ addonId: "swingfolio-addon", href: "/addons/swingfolio" }),
      ]),
    );
  });

  it("gives a bare-id add-on precedence over a suffixed peer for the shared slug", () => {
    // "foo" and "foo-addon" both resolve slug "foo"; exact-id ownership wins.
    setInstalledAddonIds(["foo", "foo-addon"]);

    registerAddonRoute("foo", { path: "/addon/foo", routeId: "own" });
    expect(getDynamicRoutes()).toEqual(
      expect.arrayContaining([expect.objectContaining({ addonId: "foo", href: "/addon/foo" })]),
    );

    // The suffixed peer cannot co-own the "foo" slug.
    expect(() =>
      registerAddonRoute("foo-addon", { path: "/addon/foo", routeId: "shadow" }),
    ).toThrow("cannot register route");
  });

  it("blocks a different-cased squat of a reserved namespace", () => {
    setInstalledAddonIds(["MyWidget-addon", "evil-addon"]);

    // Router matching is case-insensitive; the reservation must be too.
    expect(() =>
      registerAddonRoute("evil-addon", { path: "/addon/mywidget", routeId: "hijack" }),
    ).toThrow("cannot register route");
  });

  it("still allows a genuinely custom namespace that no installed add-on owns", () => {
    setInstalledAddonIds(["goal-progress-tracker-addon", "evil-addon"]);

    // investment-target-tracker is nobody's identity → first-come-first-served.
    registerAddonRoute("goal-progress-tracker-addon", {
      path: "/addon/investment-target-tracker",
      routeId: "investment-target-tracker",
    });
    expect(getDynamicRoutes()).toEqual(
      expect.arrayContaining([expect.objectContaining({ addonId: "goal-progress-tracker-addon" })]),
    );
  });

  it("blocks an add-on from self-authorizing another add-on namespace", () => {
    expect(() =>
      registerAddonNavItem("evil-addon", {
        id: "victim",
        label: "Victim",
        route: "/addon/victim-addon",
      }),
    ).toThrow("cannot register sidebar route");

    expect(() =>
      registerAddonRoute("evil-addon", {
        path: "/addon/victim-addon/dashboard",
        routeId: "/addon/victim-addon/dashboard",
      }),
    ).toThrow("cannot register route");
  });
});

describe("addon external links", () => {
  const permissions = [
    {
      category: "external-links",
      purpose: "Open the provider sign-in page",
      functions: [{ name: "openExternal", isDeclared: true, isDetected: false }],
    },
  ];
  const options = { addonName: "Bank Sync", approvedNetworkHosts: ["auth.provider.example"] };

  // Waits for the confirmation dialog request, then answers it.
  async function answerConfirmation(confirmed: boolean) {
    await vi.waitFor(() => expect(getAddonExternalUrlConfirmation()).not.toBeNull());
    const request = getAddonExternalUrlConfirmation();
    settleAddonExternalUrlConfirmation(confirmed);
    return request;
  }

  let unmountDialog: () => void;

  beforeEach(() => {
    unmountDialog = mountAddonExternalUrlConfirmationDialog();
  });

  afterEach(() => {
    unmountDialog();
    vi.mocked(openUrlInBrowser).mockClear();
  });

  it("asks the user, then opens the normalized URL through the platform adapter", async () => {
    const api = createAddonHostAPI("bank-addon", permissions, options);

    const opening = api.navigation.openExternal("HTTPS://Auth.Provider.Example/start?state=abc");
    const request = await answerConfirmation(true);
    await opening;

    // The dialog shows the addon name and host, never the full URL.
    expect(request).toEqual({
      addonId: "bank-addon",
      addonName: "Bank Sync",
      host: "auth.provider.example",
    });
    expect(openUrlInBrowser).toHaveBeenCalledTimes(1);
    expect(openUrlInBrowser).toHaveBeenCalledWith("https://auth.provider.example/start?state=abc");
  });

  it("does not open anything when the user declines", async () => {
    const api = createAddonHostAPI("bank-addon", permissions, options);

    const opening = api.navigation.openExternal("https://auth.provider.example/start");
    const rejected = expect(opening).rejects.toThrow("The user declined to open the external URL");
    await answerConfirmation(false);
    await rejected;

    expect(openUrlInBrowser).not.toHaveBeenCalled();
  });

  it("refuses a second request while one is waiting for confirmation", async () => {
    const api = createAddonHostAPI("bank-addon", permissions, options);

    const first = api.navigation.openExternal("https://auth.provider.example/first");
    await vi.waitFor(() => expect(getAddonExternalUrlConfirmation()).not.toBeNull());
    await expect(
      api.navigation.openExternal("https://auth.provider.example/second"),
    ).rejects.toThrow("already waiting for confirmation");
    await answerConfirmation(true);
    await first;

    expect(openUrlInBrowser).toHaveBeenCalledTimes(1);
    expect(openUrlInBrowser).toHaveBeenCalledWith("https://auth.provider.example/first");
  });

  it("shows a non-default port with the host", async () => {
    const api = createAddonHostAPI("bank-addon", permissions, options);

    const opening = api.navigation.openExternal("https://auth.provider.example:8443/start");
    const request = await answerConfirmation(true);
    await opening;

    expect(request?.host).toBe("auth.provider.example:8443");
    expect(openUrlInBrowser).toHaveBeenCalledWith("https://auth.provider.example:8443/start");
  });

  it("refuses without asking while the dialog is unmounted", async () => {
    unmountDialog();
    const api = createAddonHostAPI("bank-addon", permissions, options);

    await expect(api.navigation.openExternal("https://auth.provider.example/")).rejects.toThrow(
      "cannot be confirmed right now",
    );
    expect(getAddonExternalUrlConfirmation()).toBeNull();
    expect(openUrlInBrowser).not.toHaveBeenCalled();
  });

  it("falls back to the addon id when the manifest has no name", async () => {
    const api = createAddonHostAPI("bank-addon", permissions, {
      approvedNetworkHosts: ["auth.provider.example"],
    });

    const opening = api.navigation.openExternal("https://auth.provider.example/");
    const request = await answerConfirmation(true);
    await opening;

    expect(request?.addonName).toBe("bank-addon");
  });

  it("replaces launcher errors, which can echo the URL, with a fixed message", async () => {
    vi.mocked(openUrlInBrowser).mockRejectedValueOnce(
      new Error(
        'Failed to open external link: Launcher "/usr/bin/open" "--" "https://auth.provider.example/start?state=very-secret" failed',
      ),
    );
    const api = createAddonHostAPI("bank-addon", permissions, options);

    const opening = api.navigation
      .openExternal("https://auth.provider.example/start?state=very-secret")
      .then(
        () => undefined,
        (reason: unknown) => reason,
      );
    await answerConfirmation(true);
    const error = await opening;

    expect(error).toBeInstanceOf(Error);
    expect((error as Error).message).toBe("Could not open the external URL");
    expect((error as Error).message).not.toContain("very-secret");
    expect((error as Error).message).not.toContain("auth.provider.example");
  });

  it("refuses hosts the user has not approved without asking", async () => {
    const api = createAddonHostAPI("bank-addon", permissions, options);

    await expect(api.navigation.openExternal("https://attacker.test/?d=1")).rejects.toThrow(
      "not an approved network host",
    );
    await expect(api.navigation.openExternal("http://auth.provider.example/")).rejects.toThrow(
      "HTTPS",
    );
    expect(getAddonExternalUrlConfirmation()).toBeNull();
    expect(openUrlInBrowser).not.toHaveBeenCalled();
  });

  it("does not open subdomains of an approved wildcard host", async () => {
    const api = createAddonHostAPI("bank-addon", permissions, {
      approvedNetworkHosts: ["*.provider.example"],
    });

    await expect(api.navigation.openExternal("https://auth.provider.example/")).rejects.toThrow(
      "not an approved network host",
    );
    expect(openUrlInBrowser).not.toHaveBeenCalled();
  });

  it("refuses every URL when the addon has no approved network host", async () => {
    const api = createAddonHostAPI("bank-addon", permissions);

    await expect(api.navigation.openExternal("https://auth.provider.example/")).rejects.toThrow(
      "not an approved network host",
    );
    expect(openUrlInBrowser).not.toHaveBeenCalled();
  });

  it("refuses addons without the external-links permission without asking", async () => {
    const api = createAddonHostAPI("bank-addon", [], options);

    await expect(
      api.navigation.openExternal("https://auth.provider.example/"),
    ).rejects.toMatchObject({ name: "AddonPermissionDenied" });
    expect(getAddonExternalUrlConfirmation()).toBeNull();
    expect(openUrlInBrowser).not.toHaveBeenCalled();
  });
});
