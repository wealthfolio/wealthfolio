import { QueryClient } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, onTestFinished, vi } from "vitest";

const web = vi.hoisted(() => ({
  isWeb: false,
  register: vi.fn<(addonId: string, state: string) => Promise<string>>(),
  poll: vi.fn<(flowId: string) => Promise<unknown>>(),
  release: vi.fn<(flowId: string) => Promise<void>>(),
}));

vi.mock("@/adapters", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/adapters")>()),
  calculatePerformanceHistory: vi.fn(),
  calculatePerformanceSummary: vi.fn(),
  getAccounts: vi.fn(),
  getHoldings: vi.fn(),
  get isWeb() {
    return web.isWeb;
  },
  get isTauri() {
    return !web.isWeb;
  },
  openUrlInBrowser: vi.fn().mockResolvedValue(undefined),
  updateSettings: vi.fn(),
  registerAddonRedirectFlow: web.register,
  pollAddonRedirectFlow: web.poll,
  releaseAddonRedirectFlow: web.release,
}));

vi.mock("@/features/profiles/session", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/features/profiles/session")>()),
  profileScope: vi.fn(() => "scope-1"),
}));

import {
  calculatePerformanceHistory,
  calculatePerformanceSummary,
  getAccounts,
  getHoldings,
  openUrlInBrowser,
  updateSettings,
} from "@/adapters";
import { HoldingType } from "@/lib/constants";
import { QueryKeys } from "@/lib/query-keys";
import type { Holding, PerformanceResult, Settings } from "@/lib/types";
import { profileScope } from "@/features/profiles/session";
import {
  deliverAddonRedirectCallback,
  mountAddonRedirectListener,
  pollAddonRedirectRelaysNow,
} from "./addon-redirect-flow";
import {
  getAddonExternalUrlConfirmation,
  mountAddonExternalUrlConfirmationDialog,
  settleAddonExternalUrlConfirmation,
} from "./addon-external-url-confirm";
import {
  clearAddonRegistrations,
  createAddonHostAPI,
  getDynamicRoutes,
  isInitialAddonLoadSettled,
  markInitialAddonLoadSettled,
  registerAddonNavItem,
  registerAddonRoute,
  setAddonQueryClient,
  setInstalledAddonIds,
  subscribeToNavigationUpdates,
} from "./addons-runtime-context";

describe("initial add-on load", () => {
  it("settles once and notifies navigation listeners once", () => {
    const listener = vi.fn();
    const unsubscribe = subscribeToNavigationUpdates(listener);

    expect(isInitialAddonLoadSettled()).toBe(false);
    markInitialAddonLoadSettled();
    // Second call (e.g. reloadAllAddons) must be a no-op: no extra notify.
    markInitialAddonLoadSettled();

    expect(isInitialAddonLoadSettled()).toBe(true);
    expect(listener).toHaveBeenCalledTimes(1);
    unsubscribe();
  });
});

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

describe("addon accounts", () => {
  it("asks the account adapter for archived accounts only when the addon does", async () => {
    vi.mocked(getAccounts).mockResolvedValue([]);
    const api = createAddonHostAPI("bank-addon", [
      {
        category: "accounts",
        purpose: "Follow linked accounts",
        functions: [{ name: "getAll", isDeclared: true, isDetected: false }],
      },
    ]);

    await api.accounts.getAll();
    await api.accounts.getAll(true);

    expect(vi.mocked(getAccounts).mock.calls.map(([includeArchived]) => includeArchived)).toEqual([
      undefined,
      true,
    ]);
  });
});

describe("addon portfolio holdings", () => {
  it("reads both accounts for TOTAL and only the selected account for an account ID", async () => {
    const holdings: Holding[] = ["account-a", "account-b"].map((accountId) => ({
      id: `position-${accountId}`,
      accountId,
      holdingType: HoldingType.SECURITY,
      quantity: 1,
      localCurrency: "USD",
      baseCurrency: "USD",
      marketValue: { local: 100, base: 100 },
      weight: null,
      asOfDate: "2026-01-01",
    }));
    vi.mocked(getHoldings).mockImplementation(async (filter) => {
      if (filter.type === "all") return holdings;
      if (filter.type === "account")
        return holdings.filter((h) => h.accountId === filter.accountId);
      throw new Error("Unexpected holdings scope");
    });

    const api = createAddonHostAPI("sentiment-addon", [
      {
        category: "portfolio",
        purpose: "Read portfolio holdings",
        functions: [{ name: "getHoldings", isDeclared: true, isDetected: true }],
      },
    ]);
    await expect(api.portfolio.getHoldings("TOTAL")).resolves.toEqual(holdings);
    await expect(api.portfolio.getHoldings("account-a")).resolves.toEqual([holdings[0]]);
  });
});

describe("addon performance", () => {
  it.each(["getProfile", "updateProfile"])(
    "filters the selected risk-free security with asset grant %s",
    async (assetGrant) => {
      const ratios = {
        riskFreeRate: 0.03,
        sharpeVolatility: 0.1,
        sharpeRatio: 1.2,
        sortinoRatio: 1.5,
      };
      const riskFreeAsset = { id: "proxy", name: "Synthetic cash fund" };
      const response = {
        scope: { id: "account-a", currency: "USD" },
        risk: { ...ratios, riskFreeAsset },
      } as PerformanceResult;
      vi.mocked(calculatePerformanceHistory).mockResolvedValue(response);
      vi.mocked(calculatePerformanceSummary).mockResolvedValue(response);
      const api = createAddonHostAPI("performance-addon", [
        {
          category: "performance",
          purpose: "Read performance",
          functions: ["calculateHistory", "calculateSummary"].map((name) => ({
            name,
            isDeclared: true,
            isDetected: true,
          })),
        },
        {
          category: "assets",
          purpose: "Access asset profiles",
          functions: [{ name: assetGrant, isDeclared: true, isDetected: true }],
        },
      ]);
      const expectedRisk = assetGrant === "getProfile" ? response.risk : ratios;
      const [history, scopedHistory, summary] = await Promise.all([
        api.performance.calculateHistory("account", "account-a"),
        api.performance.calculateHistory("account", {
          type: "accounts",
          accountIds: ["account-a"],
        }),
        api.performance.calculateSummary({ itemType: "account", itemId: "account-a" }),
      ]);

      for (const result of [history, scopedHistory, summary]) {
        expect(result).toStrictEqual({ ...response, risk: expectedRisk });
      }
      expect(response.risk.riskFreeAsset).toEqual(riskFreeAsset);
    },
  );
});

describe("addon settings", () => {
  it.each([{ riskFreeRatePercent: "4" }, { baseCurrency: "EUR" }])(
    "refreshes risk-free caches after saving %j",
    async (update) => {
      vi.mocked(updateSettings).mockResolvedValueOnce(update as Settings);
      const queryClient = new QueryClient();
      onTestFinished(() => {
        setAddonQueryClient(undefined);
        queryClient.clear();
      });
      setAddonQueryClient(queryClient);

      const settingsKey = [QueryKeys.SETTINGS];
      const historyKey = [QueryKeys.PERFORMANCE_HISTORY, "account", "account-a"];
      const summaryKey = [QueryKeys.PERFORMANCE_SUMMARY, "account", "account-a"];
      queryClient.setQueryData(settingsKey, { riskFreeAssetId: "proxy" });
      queryClient.setQueryData(summaryKey, { riskFreeAssetId: "proxy" });
      void queryClient
        .fetchQuery({ queryKey: historyKey, queryFn: () => new Promise(() => {}) })
        .catch(() => undefined);
      expect(queryClient.getQueryState(historyKey)?.fetchStatus).toBe("fetching");

      const api = createAddonHostAPI("settings-addon", [
        {
          category: "settings",
          purpose: "Update settings",
          functions: [{ name: "update", isDeclared: true, isDetected: true }],
        },
      ]);
      await expect(api.settings.update(update)).resolves.toEqual(update);

      expect(queryClient.getQueryState(historyKey)?.fetchStatus).toBe("idle");
      for (const queryKey of [settingsKey, historyKey, summaryKey]) {
        expect(queryClient.getQueryState(queryKey)?.isInvalidated).toBe(true);
      }
    },
  );
});

describe("addon approved network hosts", () => {
  it("returns the approved manifest entries without asking for a permission", async () => {
    const approved = ["*.provider.example", "api.bank.example"];
    const api = createAddonHostAPI("bank-addon", [], { approvedNetworkHosts: approved });

    const hosts = await api.network.getApprovedHosts();
    expect(hosts).toEqual(["*.provider.example", "api.bank.example"]);

    // The addon gets a copy: changing it leaves the host's list intact.
    hosts.push("evil.example");
    expect(await api.network.getApprovedHosts()).toEqual(approved);
  });

  it("normalizes dev manifest entries the way installed manifests store them", async () => {
    const api = createAddonHostAPI("bank-addon", [], {
      approvedNetworkHosts: [" API.Bank.Example. ", "api.bank.example", "*.Provider.example"],
    });
    expect(await api.network.getApprovedHosts()).toEqual([
      "*.provider.example",
      "api.bank.example",
    ]);
  });

  it("returns an empty list when the user approved no host", async () => {
    const api = createAddonHostAPI("bank-addon", []);
    expect(await api.network.getApprovedHosts()).toEqual([]);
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

describe("addon redirect flows", () => {
  const permissions = [
    {
      category: "external-links",
      purpose: "Sign in at the provider",
      functions: [{ name: "startRedirectFlow", isDeclared: true, isDetected: false }],
    },
  ];
  const options = { addonName: "Bank Sync", approvedNetworkHosts: ["auth.provider.example"] };
  const STATE = "state-0123456789abcdef";
  const CODE = "very-secret-code";
  const CALLBACK = `wealthfolio://addon/bank-addon/callback?code=${CODE}&state=${STATE}`;
  const currentScope = (scopeId: string) => scopeId === "scope-1";

  async function answerConfirmation(confirmed: boolean) {
    await vi.waitFor(() => expect(getAddonExternalUrlConfirmation()).not.toBeNull());
    const request = getAddonExternalUrlConfirmation();
    settleAddonExternalUrlConfirmation(confirmed);
    return request;
  }

  let unmountDialog: () => void;
  let unmountListener: () => void;

  beforeEach(() => {
    unmountDialog = mountAddonExternalUrlConfirmationDialog();
    unmountListener = mountAddonRedirectListener();
  });

  afterEach(() => {
    unmountListener();
    unmountDialog();
    vi.mocked(openUrlInBrowser).mockReset().mockResolvedValue(undefined);
  });

  it("gives the addon its callback address without any permission", async () => {
    const api = createAddonHostAPI("bank-addon", []);

    await expect(api.navigation.getRedirectUri()).resolves.toBe(
      "wealthfolio://addon/bank-addon/callback",
    );
  });

  it("asks the user, registers the flow before opening, and resolves with the callback", async () => {
    // The callback arrives while the page opens: it must already find the flow.
    vi.mocked(openUrlInBrowser).mockImplementationOnce(async () => {
      deliverAddonRedirectCallback(CALLBACK, currentScope);
    });
    const api = createAddonHostAPI("bank-addon", permissions, options);

    const flow = api.navigation.startRedirectFlow({
      url: "HTTPS://Auth.Provider.Example/start?session=1",
      state: STATE,
    });
    const request = await answerConfirmation(true);

    await expect(flow).resolves.toEqual({ code: CODE, state: STATE });
    expect(request).toEqual({
      addonId: "bank-addon",
      addonName: "Bank Sync",
      host: "auth.provider.example",
      returnsResult: true,
    });
    expect(openUrlInBrowser).toHaveBeenCalledExactlyOnceWith(
      "https://auth.provider.example/start?session=1",
    );
  });

  it("delivers nothing to another addon's flow", async () => {
    const api = createAddonHostAPI("bank-addon", permissions, options);
    const flow = api.navigation.startRedirectFlow({
      url: "https://auth.provider.example/start",
      state: STATE,
    });
    await answerConfirmation(true);
    await vi.waitFor(() => expect(openUrlInBrowser).toHaveBeenCalled());
    let settled = false;
    void flow.then(
      () => (settled = true),
      () => (settled = true),
    );

    deliverAddonRedirectCallback(
      `wealthfolio://addon/other-addon/callback?code=${CODE}&state=${STATE}`,
      currentScope,
    );
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(settled).toBe(false);

    unmountListener();
    await expect(flow).rejects.toThrow("The sign-in was cancelled");
    unmountListener = mountAddonRedirectListener();
  });

  it("does not open anything or wait when the user declines", async () => {
    const api = createAddonHostAPI("bank-addon", permissions, options);

    const flow = api.navigation.startRedirectFlow({
      url: "https://auth.provider.example/start",
      state: STATE,
    });
    const rejected = expect(flow).rejects.toThrow("The user declined to open the external URL");
    await answerConfirmation(false);
    await rejected;

    expect(openUrlInBrowser).not.toHaveBeenCalled();
  });

  it("applies the openExternal URL checks without asking", async () => {
    const api = createAddonHostAPI("bank-addon", permissions, options);

    for (const [url, message] of [
      ["http://auth.provider.example/", "HTTPS"],
      ["https://attacker.test/?d=1", "not an approved network host"],
      ["https://user@auth.provider.example/", "credentials"],
      ["https://127.0.0.1/", "host is not allowed"],
      ["/settings", "absolute URL"],
    ]) {
      await expect(api.navigation.startRedirectFlow({ url, state: STATE })).rejects.toThrow(
        message,
      );
    }
    const wildcard = createAddonHostAPI("bank-addon", permissions, {
      approvedNetworkHosts: ["*.provider.example"],
    });
    await expect(
      wildcard.navigation.startRedirectFlow({
        url: "https://auth.provider.example/",
        state: STATE,
      }),
    ).rejects.toThrow("not an approved network host");
    expect(getAddonExternalUrlConfirmation()).toBeNull();
    expect(openUrlInBrowser).not.toHaveBeenCalled();
  });

  it("refuses an invalid state or missing options without asking", async () => {
    const api = createAddonHostAPI("bank-addon", permissions, options);

    await expect(
      api.navigation.startRedirectFlow({ url: "https://auth.provider.example/", state: "short" }),
    ).rejects.toThrow("16 to 512 URL-safe characters");
    await expect(
      api.navigation.startRedirectFlow(undefined as unknown as { url: string; state: string }),
    ).rejects.toThrow("must be a string");
    expect(getAddonExternalUrlConfirmation()).toBeNull();
  });

  it("refuses addons without the startRedirectFlow permission without asking", async () => {
    const api = createAddonHostAPI(
      "bank-addon",
      [
        {
          category: "external-links",
          purpose: "Open the provider page",
          functions: [{ name: "openExternal", isDeclared: true, isDetected: false }],
        },
      ],
      options,
    );

    await expect(
      api.navigation.startRedirectFlow({ url: "https://auth.provider.example/", state: STATE }),
    ).rejects.toMatchObject({ name: "AddonPermissionDenied" });
    expect(getAddonExternalUrlConfirmation()).toBeNull();
  });

  it("refuses without asking while no callback can be received", async () => {
    unmountListener();
    const api = createAddonHostAPI("bank-addon", permissions, options);

    await expect(
      api.navigation.startRedirectFlow({ url: "https://auth.provider.example/", state: STATE }),
    ).rejects.toThrow("Sign-in results cannot be received right now");

    unmountListener = mountAddonRedirectListener(false);
    await expect(
      api.navigation.startRedirectFlow({ url: "https://auth.provider.example/", state: STATE }),
    ).rejects.toThrow("Sign-in redirects are not available in the mobile app");
    expect(getAddonExternalUrlConfirmation()).toBeNull();
    expect(openUrlInBrowser).not.toHaveBeenCalled();
  });

  it("does not open the page once the profile session is gone", async () => {
    vi.mocked(profileScope).mockImplementationOnce(() => {
      throw new Error("PROFILE_LOCKED");
    });
    const api = createAddonHostAPI("bank-addon", permissions, options);

    const flow = api.navigation.startRedirectFlow({
      url: "https://auth.provider.example/",
      state: STATE,
    });
    const rejected = expect(flow).rejects.toThrow("Sign-in results cannot be received right now");
    await answerConfirmation(true);
    await rejected;
    expect(openUrlInBrowser).not.toHaveBeenCalled();
  });

  it("ends the flow with a fixed message when the page cannot open", async () => {
    vi.mocked(openUrlInBrowser).mockRejectedValueOnce(
      new Error(`Launcher failed for https://auth.provider.example/start?state=${STATE}`),
    );
    const api = createAddonHostAPI("bank-addon", permissions, options);

    const flow = api.navigation
      .startRedirectFlow({
        url: `https://auth.provider.example/start?state=${STATE}`,
        state: STATE,
      })
      .then(
        () => undefined,
        (reason: unknown) => reason,
      );
    await answerConfirmation(true);
    const error = (await flow) as Error;

    expect(error.message).toBe("Could not open the external URL");
    expect(error.message).not.toContain(STATE);
    // The flow ended with the failure: a callback no longer resolves anything.
    expect(() => deliverAddonRedirectCallback(CALLBACK, currentScope)).not.toThrow();
  });

  it("keeps the newer flow waiting when an earlier call's page fails to open", async () => {
    let failFirstLaunch!: () => void;
    vi.mocked(openUrlInBrowser).mockImplementationOnce(
      () => new Promise<void>((_resolve, reject) => (failFirstLaunch = () => reject(new Error()))),
    );
    const api = createAddonHostAPI("bank-addon", permissions, options);
    const NEWER_STATE = "state-fedcba9876543210";

    const first = api.navigation
      .startRedirectFlow({ url: "https://auth.provider.example/start", state: STATE })
      .catch((reason: unknown) => reason);
    await answerConfirmation(true);
    await vi.waitFor(() => expect(openUrlInBrowser).toHaveBeenCalledTimes(1));
    const second = api.navigation.startRedirectFlow({
      url: "https://auth.provider.example/start",
      state: NEWER_STATE,
    });
    await answerConfirmation(true);
    await vi.waitFor(() => expect(openUrlInBrowser).toHaveBeenCalledTimes(2));

    failFirstLaunch();
    expect(((await first) as Error).message).toBe("Could not open the external URL");
    deliverAddonRedirectCallback(
      `wealthfolio://addon/bank-addon/callback?code=${CODE}&state=${NEWER_STATE}`,
      currentScope,
    );

    await expect(second).resolves.toEqual({ code: CODE, state: NEWER_STATE });
  });
});

describe("addon redirect flows on the web build", () => {
  const permissions = [
    {
      category: "external-links",
      purpose: "Sign in at the provider",
      functions: [{ name: "startRedirectFlow", isDeclared: true, isDetected: false }],
    },
  ];
  const options = { addonName: "Bank Sync", approvedNetworkHosts: ["auth.provider.example"] };
  const STATE = "state-0123456789abcdef";
  const CODE = "very-secret-code";

  let unmountDialog: () => void;
  let unmountListener: () => void;
  let finishRegistration: (flowId: string) => void;
  let failRegistration: (error: Error) => void;

  beforeEach(() => {
    web.isWeb = true;
    web.register.mockImplementation(
      () =>
        new Promise<string>((resolve, reject) => {
          finishRegistration = resolve;
          failRegistration = reject;
        }),
    );
    web.poll.mockResolvedValue({ status: "pending" });
    web.release.mockResolvedValue(undefined);
    unmountDialog = mountAddonExternalUrlConfirmationDialog();
    unmountListener = mountAddonRedirectListener();
  });

  afterEach(async () => {
    unmountListener();
    unmountDialog();
    await new Promise((resolve) => setTimeout(resolve, 0));
    web.isWeb = false;
    vi.mocked(openUrlInBrowser).mockReset().mockResolvedValue(undefined);
    web.register.mockReset();
    web.poll.mockReset();
    web.release.mockReset();
  });

  it("gives the addon a callback page on this instance", async () => {
    vi.stubGlobal("window", { location: { origin: "https://wealthfolio.example" } });
    const api = createAddonHostAPI("bank-addon", []);

    try {
      await expect(api.navigation.getRedirectUri()).resolves.toBe(
        "https://wealthfolio.example/addon-callback/bank-addon",
      );
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("registers the relay while the user reads, enables confirming once it is ready, then polls it", async () => {
    const api = createAddonHostAPI("bank-addon", permissions, options);
    const flow = api.navigation.startRedirectFlow({
      url: "https://auth.provider.example/start",
      state: STATE,
    });

    await vi.waitFor(() => expect(getAddonExternalUrlConfirmation()).not.toBeNull());
    expect(web.register).toHaveBeenCalledExactlyOnceWith("bank-addon", STATE);
    expect(getAddonExternalUrlConfirmation()?.preparing).toBe(true);
    // Confirming is ignored until the server holds the flow.
    settleAddonExternalUrlConfirmation(true);
    expect(getAddonExternalUrlConfirmation()).not.toBeNull();

    finishRegistration("flow-1");
    await vi.waitFor(() => expect(getAddonExternalUrlConfirmation()?.preparing).toBeUndefined());
    web.poll.mockResolvedValueOnce({ status: "completed", result: { code: CODE, state: STATE } });
    settleAddonExternalUrlConfirmation(true);
    await vi.waitFor(() => expect(openUrlInBrowser).toHaveBeenCalledTimes(1));
    pollAddonRedirectRelaysNow();

    await expect(flow).resolves.toEqual({ code: CODE, state: STATE });
    expect(web.poll).toHaveBeenCalledWith("flow-1");
    expect(web.release).not.toHaveBeenCalled();
  });

  it("releases the relay and opens nothing when the user declines", async () => {
    const api = createAddonHostAPI("bank-addon", permissions, options);
    const flow = api.navigation.startRedirectFlow({
      url: "https://auth.provider.example/start",
      state: STATE,
    });
    const rejected = expect(flow).rejects.toThrow("The user declined to open the external URL");
    await vi.waitFor(() => expect(getAddonExternalUrlConfirmation()).not.toBeNull());
    settleAddonExternalUrlConfirmation(false);
    await rejected;
    finishRegistration("flow-1");

    await vi.waitFor(() => expect(web.release).toHaveBeenCalledExactlyOnceWith("flow-1"));
    expect(openUrlInBrowser).not.toHaveBeenCalled();
  });

  it("registers nothing for a call the dialog refuses, so the waiting relay keeps its flow", async () => {
    const api = createAddonHostAPI("bank-addon", permissions, options);
    const first = api.navigation.startRedirectFlow({
      url: "https://auth.provider.example/start",
      state: STATE,
    });
    await vi.waitFor(() => expect(getAddonExternalUrlConfirmation()).not.toBeNull());

    await expect(
      api.navigation.startRedirectFlow({
        url: "https://auth.provider.example/start",
        state: "state-fedcba9876543210",
      }),
    ).rejects.toThrow("Another external URL is already waiting for confirmation");
    expect(web.register).toHaveBeenCalledExactlyOnceWith("bank-addon", STATE);

    finishRegistration("flow-1");
    await vi.waitFor(() => expect(getAddonExternalUrlConfirmation()?.preparing).toBeUndefined());
    web.poll.mockResolvedValueOnce({ status: "completed", result: { code: CODE, state: STATE } });
    settleAddonExternalUrlConfirmation(true);
    await vi.waitFor(() => expect(openUrlInBrowser).toHaveBeenCalledTimes(1));
    pollAddonRedirectRelaysNow();

    await expect(first).resolves.toEqual({ code: CODE, state: STATE });
    expect(web.release).not.toHaveBeenCalled();
  });

  it("closes the dialog and opens nothing when the relay cannot register", async () => {
    const api = createAddonHostAPI("bank-addon", permissions, options);
    const flow = api.navigation.startRedirectFlow({
      url: "https://auth.provider.example/start",
      state: STATE,
    });
    const rejected = expect(flow).rejects.toThrow("Sign-in results cannot be received right now");
    await vi.waitFor(() => expect(getAddonExternalUrlConfirmation()).not.toBeNull());
    failRegistration(new Error(`HTTP 500 for ${STATE}`));

    await rejected;
    expect(getAddonExternalUrlConfirmation()).toBeNull();
    expect(openUrlInBrowser).not.toHaveBeenCalled();
    expect(web.release).not.toHaveBeenCalled();
  });
});
