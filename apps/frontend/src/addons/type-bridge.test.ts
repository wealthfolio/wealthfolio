// @vitest-environment node

import { vi, describe, it, expect } from "vitest";
import { createPermissionGuard, createSDKHostAPIBridge, type InternalHostAPI } from "./type-bridge";
import { deriveRuleId } from "./spending-rule-key";
import { getPermissionCategory, isBaselineCategory } from "@wealthfolio/addon-sdk";
import type {
  BudgetTarget as SDKBudgetTarget,
  InternalTransferPairRequest,
} from "@wealthfolio/addon-sdk";

describe("Addon Type Bridge", () => {
  describe("createSDKHostAPIBridge", () => {
    it("should create logger with addon prefix", () => {
      // Mock the internal API logger functions
      const mockLogError = vi.fn();
      const mockLogInfo = vi.fn();
      const mockLogWarn = vi.fn();
      const mockLogTrace = vi.fn();
      const mockLogDebug = vi.fn();

      // Create a minimal mock internal API with just the logger functions
      const mockInternalAPI: Partial<InternalHostAPI> = {
        logError: mockLogError,
        logInfo: mockLogInfo,
        logWarn: mockLogWarn,
        logTrace: mockLogTrace,
        logDebug: mockLogDebug,
      };

      // Create the SDK bridge with a test addon ID
      const sdkAPI = createSDKHostAPIBridge(mockInternalAPI as InternalHostAPI, "test-addon");

      // Test that logger methods add the addon prefix
      sdkAPI.logger.error("test error message");
      sdkAPI.logger.info("test info message");
      sdkAPI.logger.warn("test warning message");
      sdkAPI.logger.trace("test trace message");
      sdkAPI.logger.debug("test debug message");

      // Verify the logger functions were called with prefixed messages
      expect(mockLogError).toHaveBeenCalledWith("[test-addon] test error message");
      expect(mockLogInfo).toHaveBeenCalledWith("[test-addon] test info message");
      expect(mockLogWarn).toHaveBeenCalledWith("[test-addon] test warning message");
      expect(mockLogTrace).toHaveBeenCalledWith("[test-addon] test trace message");
      expect(mockLogDebug).toHaveBeenCalledWith("[test-addon] test debug message");
    });

    it("should use default addon ID when none provided", () => {
      const mockLogInfo = vi.fn();

      const mockInternalAPI: Partial<InternalHostAPI> = {
        logInfo: mockLogInfo,
      };

      // Create the SDK bridge without addon ID
      const sdkAPI = createSDKHostAPIBridge(mockInternalAPI as InternalHostAPI);

      sdkAPI.logger.info("test message");

      // Should use default addon ID
      expect(mockLogInfo).toHaveBeenCalledWith("[unknown-addon] test message");
    });

    it("should handle empty addon ID", () => {
      const mockLogInfo = vi.fn();

      const mockInternalAPI: Partial<InternalHostAPI> = {
        logInfo: mockLogInfo,
      };

      // Create the SDK bridge with empty addon ID
      const sdkAPI = createSDKHostAPIBridge(mockInternalAPI as InternalHostAPI, "");

      sdkAPI.logger.info("test message");

      // Should fallback to default addon ID for empty string
      expect(mockLogInfo).toHaveBeenCalledWith("[unknown-addon] test message");
    });

    it("should enforce granted function permissions", () => {
      const mockGetHoldings = vi.fn();
      const mockUpdateSettings = vi.fn();
      const guard = createPermissionGuard("test-addon", [
        {
          category: "portfolio",
          purpose: "Portfolio access",
          functions: [{ name: "getHoldings", isDeclared: true, isDetected: false }],
        },
      ]);

      const sdkAPI = createSDKHostAPIBridge(
        {
          getHoldings: mockGetHoldings,
          updateSettings: mockUpdateSettings,
          logError: vi.fn(),
          logInfo: vi.fn(),
          logWarn: vi.fn(),
          logTrace: vi.fn(),
          logDebug: vi.fn(),
        } as unknown as InternalHostAPI,
        "test-addon",
        guard,
      );

      sdkAPI.portfolio.getHoldings("account-1");

      expect(mockGetHoldings).toHaveBeenCalledWith("account-1");
      expect(() => sdkAPI.settings.update({})).toThrow(
        "Addon 'test-addon' is not allowed to call settings.update",
      );
    });

    it.each([
      ["with declared permissions", true],
      ["without a permission guard", false],
    ])("accounts.getAll forwards includeArchived %s", async (_name, guarded) => {
      const active = { id: "active", isArchived: false };
      const archived = { id: "archived", isArchived: true };
      const getAccounts = vi.fn((includeArchived?: boolean) =>
        Promise.resolve(includeArchived ? [active, archived] : [active]),
      );
      const guard = createPermissionGuard("test-addon", [
        {
          category: "accounts",
          purpose: "Follow linked accounts",
          functions: [{ name: "getAll", isDeclared: true, isDetected: false }],
        },
      ]);
      const sdkAPI = createSDKHostAPIBridge(
        { getAccounts } as unknown as InternalHostAPI,
        "test-addon",
        guarded ? guard : undefined,
      );

      expect(await sdkAPI.accounts.getAll()).toEqual([active]);
      expect(await sdkAPI.accounts.getAll(false)).toEqual([active]);
      expect(await sdkAPI.accounts.getAll(true)).toEqual([active, archived]);
      expect(getAccounts.mock.calls.map(([includeArchived]) => includeArchived)).toEqual([
        undefined,
        false,
        true,
      ]);
    });

    it("keeps the orders of accounts and groups out of the settings add-ons read and write", async () => {
      const stored = {
        theme: "dark",
        accountOrder: ["account-1"],
        accountGroupOrder: ["grp:Retirement"],
      };
      const updateSettings = vi.fn().mockResolvedValue(stored);
      const sdkAPI = createSDKHostAPIBridge(
        {
          getSettings: vi.fn().mockResolvedValue(stored),
          updateSettings,
        } as unknown as InternalHostAPI,
        "test-addon",
      );

      expect(await sdkAPI.settings.get()).toEqual({ theme: "dark" });
      expect(await sdkAPI.settings.update(stored as never)).toEqual({ theme: "dark" });
      expect(updateSettings).toHaveBeenCalledWith({ theme: "dark" });
    });

    it("should guard and forward historical exchange-rate lookups", async () => {
      const getExchangeRatesForDates = vi.fn().mockResolvedValue([]);
      const guard = createPermissionGuard("test-addon", [
        {
          category: "currency",
          purpose: "Historical exchange rates",
          functions: [{ name: "getRatesForDates", isDeclared: true, isDetected: false }],
        },
      ]);
      const sdkAPI = createSDKHostAPIBridge(
        {
          getExchangeRatesForDates,
          logError: vi.fn(),
          logInfo: vi.fn(),
          logWarn: vi.fn(),
          logTrace: vi.fn(),
          logDebug: vi.fn(),
        } as unknown as InternalHostAPI,
        "test-addon",
        guard,
      );
      const pairs = [{ fromCurrency: "USD", toCurrency: "EUR", date: "2026-05-18" }];

      await sdkAPI.exchangeRates.getRatesForDates(pairs);

      expect(getExchangeRatesForDates).toHaveBeenCalledWith(pairs);
    });

    it("registers historical exchange-rate lookups in currency permissions", () => {
      expect(getPermissionCategory("currency")?.functions).toContain("getRatesForDates");
    });

    it("should not grant detected-only function permissions", () => {
      const guard = createPermissionGuard("test-addon", [
        {
          category: "secrets",
          purpose: "Secrets access",
          functions: [{ name: "use", isDeclared: false, isDetected: true }],
        },
      ]);

      expect(guard.canUse("secrets", "use")).toBe(false);
      expect(() => guard.assertCanUse("secrets", "use")).toThrow(
        "Addon 'test-addon' is not allowed to call secrets.use",
      );
    });

    it("marks permission denials with a distinguishable error name", () => {
      const guard = createPermissionGuard("test-addon", []);

      try {
        guard.assertCanUse("currency", "getAll");
        expect.unreachable("assertCanUse should throw");
      } catch (error) {
        expect(error).toBeInstanceOf(Error);
        expect((error as Error).name).toBe("AddonPermissionDenied");
      }
    });

    it("treats ui/query and other baseline capabilities as baseline categories", () => {
      expect(isBaselineCategory("ui")).toBe(true);
      expect(isBaselineCategory("query")).toBe(true);
      expect(isBaselineCategory("toast")).toBe(true);
      expect(isBaselineCategory("logger")).toBe(true);
      expect(isBaselineCategory("storage")).toBe(true);
      expect(isBaselineCategory("accounts")).toBe(false);
    });

    it("allows baseline capabilities without any declared permission", () => {
      const guard = createPermissionGuard("test-addon", []);

      // Baseline categories are implicit — allowed with no declaration and never throw.
      expect(guard.canUse("ui", "sidebar.addItem")).toBe(true);
      expect(guard.canUse("ui", "router.add")).toBe(true);
      expect(guard.canUse("ui", "navigation.navigate")).toBe(true);
      expect(guard.canUse("query", "invalidateQueries")).toBe(true);
      expect(guard.canUse("query", "refetchQueries")).toBe(true);
      expect(() => guard.assertCanUse("ui", "sidebar.addItem")).not.toThrow();
      expect(() => guard.assertCanUse("query", "invalidateQueries")).not.toThrow();
    });

    it("still allows baseline capabilities even when a legacy manifest declares them", () => {
      const guard = createPermissionGuard("test-addon", [
        {
          category: "ui",
          purpose: "Navigation",
          functions: ["sidebar.addItem", "router.add"],
        },
      ] as unknown as Parameters<typeof createPermissionGuard>[1]);

      expect(guard.canUse("ui", "sidebar.addItem")).toBe(true);
      expect(guard.canUse("ui", "router.add")).toBe(true);
      expect(guard.canUse("ui", "navigation.navigate")).toBe(true);
    });

    it("should not expose the raw QueryClient", () => {
      const sdkAPI = createSDKHostAPIBridge(
        {
          logError: vi.fn(),
          logInfo: vi.fn(),
          logWarn: vi.fn(),
          logTrace: vi.fn(),
          logDebug: vi.fn(),
        } as unknown as InternalHostAPI,
        "test-addon",
      );

      expect(() => sdkAPI.query.getClient()).toThrow(
        "Direct QueryClient access is not available to addons",
      );
    });

    it("should require secrets.use for network auth injection", async () => {
      const mockAddonNetworkRequest = vi.fn();
      const networkOnlyGuard = createPermissionGuard("test-addon", [
        {
          category: "network",
          purpose: "Network access",
          functions: [{ name: "request", isDeclared: true, isDetected: false }],
        },
      ]);

      const networkOnlyAPI = createSDKHostAPIBridge(
        {
          addonNetworkRequest: mockAddonNetworkRequest,
          logError: vi.fn(),
          logInfo: vi.fn(),
          logWarn: vi.fn(),
          logTrace: vi.fn(),
          logDebug: vi.fn(),
        } as unknown as InternalHostAPI,
        "test-addon",
        networkOnlyGuard,
      );

      expect(() =>
        networkOnlyAPI.network.request({
          url: "https://api.example.com/v1",
          auth: { type: "bearer", secretKey: "api-token" },
        }),
      ).toThrow("Addon 'test-addon' is not allowed to call secrets.use");
      expect(mockAddonNetworkRequest).not.toHaveBeenCalled();

      const authGuard = createPermissionGuard("test-addon", [
        {
          category: "network",
          purpose: "Network access",
          functions: [{ name: "request", isDeclared: true, isDetected: false }],
        },
        {
          category: "secrets",
          purpose: "Use network secrets",
          functions: [{ name: "use", isDeclared: true, isDetected: false }],
        },
      ]);
      const authAPI = createSDKHostAPIBridge(
        {
          addonNetworkRequest: mockAddonNetworkRequest,
          logError: vi.fn(),
          logInfo: vi.fn(),
          logWarn: vi.fn(),
          logTrace: vi.fn(),
          logDebug: vi.fn(),
        } as unknown as InternalHostAPI,
        "test-addon",
        authGuard,
      );

      await authAPI.network.request({
        url: "https://api.example.com/v1",
        timeoutSecs: 30,
        auth: { type: "bearer", secretKey: "api-token" },
      });

      expect(mockAddonNetworkRequest).toHaveBeenCalledWith({
        url: "https://api.example.com/v1",
        timeoutSecs: 30,
        auth: { type: "bearer", secretKey: "api-token" },
      });
    });

    it("requires the external-links permission to open external URLs", async () => {
      const mockOpenExternalUrl = vi.fn().mockResolvedValue(undefined);
      const internalAPI = {
        openExternalUrl: mockOpenExternalUrl,
        logError: vi.fn(),
        logInfo: vi.fn(),
        logWarn: vi.fn(),
        logTrace: vi.fn(),
        logDebug: vi.fn(),
      } as unknown as InternalHostAPI;

      const networkOnlyAPI = createSDKHostAPIBridge(
        internalAPI,
        "test-addon",
        createPermissionGuard("test-addon", [
          {
            category: "network",
            purpose: "Network access",
            functions: [{ name: "request", isDeclared: true, isDetected: false }],
          },
        ]),
      );
      await expect(
        networkOnlyAPI.navigation.openExternal("https://auth.example.com/"),
      ).rejects.toMatchObject({ name: "AddonPermissionDenied" });

      // Detected but undeclared usage is still denied.
      const detectedOnlyAPI = createSDKHostAPIBridge(
        internalAPI,
        "test-addon",
        createPermissionGuard("test-addon", [
          {
            category: "external-links",
            purpose: "Detected",
            functions: [{ name: "openExternal", isDeclared: false, isDetected: true }],
          },
        ]),
      );
      await expect(
        detectedOnlyAPI.navigation.openExternal("https://auth.example.com/"),
      ).rejects.toMatchObject({ name: "AddonPermissionDenied" });
      expect(mockOpenExternalUrl).not.toHaveBeenCalled();

      const allowedAPI = createSDKHostAPIBridge(
        internalAPI,
        "test-addon",
        createPermissionGuard("test-addon", [
          {
            category: "external-links",
            purpose: "Open the provider sign-in page",
            functions: [{ name: "openExternal", isDeclared: true, isDetected: false }],
          },
        ]),
      );
      await allowedAPI.navigation.openExternal("https://auth.example.com/");
      expect(mockOpenExternalUrl).toHaveBeenCalledWith("https://auth.example.com/");
    });

    it("requires the startRedirectFlow permission, but not for the callback address", async () => {
      const mockStartRedirectFlow = vi.fn().mockResolvedValue({ state: "s" });
      const mockGetRedirectUri = vi
        .fn()
        .mockResolvedValue("wealthfolio://addon/test-addon/callback");
      const internalAPI = {
        startAddonRedirectFlow: mockStartRedirectFlow,
        getAddonRedirectUri: mockGetRedirectUri,
        logError: vi.fn(),
        logInfo: vi.fn(),
        logWarn: vi.fn(),
        logTrace: vi.fn(),
        logDebug: vi.fn(),
      } as unknown as InternalHostAPI;
      const flow = { url: "https://auth.example.com/", state: "state-0123456789abcdef" };

      // Declaring openExternal alone does not allow redirect flows.
      const linksOnlyAPI = createSDKHostAPIBridge(
        internalAPI,
        "test-addon",
        createPermissionGuard("test-addon", [
          {
            category: "external-links",
            purpose: "Open pages",
            functions: [{ name: "openExternal", isDeclared: true, isDetected: false }],
          },
        ]),
      );
      await expect(linksOnlyAPI.navigation.startRedirectFlow(flow)).rejects.toMatchObject({
        name: "AddonPermissionDenied",
      });
      expect(mockStartRedirectFlow).not.toHaveBeenCalled();
      await expect(linksOnlyAPI.navigation.getRedirectUri()).resolves.toBe(
        "wealthfolio://addon/test-addon/callback",
      );

      const allowedAPI = createSDKHostAPIBridge(
        internalAPI,
        "test-addon",
        createPermissionGuard("test-addon", [
          {
            category: "external-links",
            purpose: "Sign in at the provider",
            functions: [{ name: "startRedirectFlow", isDeclared: true, isDetected: false }],
          },
        ]),
      );
      await allowedAPI.navigation.startRedirectFlow(flow);
      expect(mockStartRedirectFlow).toHaveBeenCalledWith(flow);
    });

    it("exposes external-links as a high-risk consent category", () => {
      expect(isBaselineCategory("external-links")).toBe(false);
      expect(getPermissionCategory("external-links")).toMatchObject({
        functions: ["openExternal", "startRedirectFlow"],
        riskLevel: "high",
      });
    });

    it("wires activities.* transfer methods to their internal implementations", () => {
      const mockGetTransferPair = vi.fn().mockResolvedValue({ transferOut: {}, transferIn: {} });
      const mockFindCandidates = vi.fn().mockResolvedValue([]);
      const mockSaveTransferPair = vi.fn().mockResolvedValue({ transferOut: {}, transferIn: {} });
      const mockLinkTransfer = vi.fn().mockResolvedValue([{}, {}]);
      const mockUnlinkTransfer = vi.fn().mockResolvedValue([{}, {}]);

      const guard = createPermissionGuard("test-addon", [
        {
          category: "activities",
          purpose: "Transfer matching",
          functions: [
            { name: "getTransferPair", isDeclared: true, isDetected: false },
            { name: "findTransferMatchCandidates", isDeclared: true, isDetected: false },
            { name: "saveTransferPair", isDeclared: true, isDetected: false },
            { name: "linkTransfer", isDeclared: true, isDetected: false },
            { name: "unlinkTransfer", isDeclared: true, isDetected: false },
          ],
        },
      ]);

      const sdkAPI = createSDKHostAPIBridge(
        {
          getTransferPairForActivity: mockGetTransferPair,
          findTransferMatchCandidates: mockFindCandidates,
          saveInternalTransferPair: mockSaveTransferPair,
          linkTransferActivities: mockLinkTransfer,
          unlinkTransferActivities: mockUnlinkTransfer,
          logError: vi.fn(),
          logInfo: vi.fn(),
          logWarn: vi.fn(),
          logTrace: vi.fn(),
          logDebug: vi.fn(),
        } as unknown as InternalHostAPI,
        "test-addon",
        guard,
      );

      sdkAPI.activities.getTransferPair("activity-1");
      expect(mockGetTransferPair).toHaveBeenCalledWith("activity-1");

      sdkAPI.activities.findTransferMatchCandidates({ activityId: "activity-1" });
      expect(mockFindCandidates).toHaveBeenCalledWith({ activityId: "activity-1" });

      const request = {
        fromAccountId: "acct-a",
        toAccountId: "acct-b",
        activityDate: "2026-01-01",
        sourceAmount: 100,
        destinationAmount: 100,
        sourceCurrency: "USD",
        destinationCurrency: "USD",
      };
      sdkAPI.activities.saveTransferPair(request);
      expect(mockSaveTransferPair).toHaveBeenCalledWith(request);

      sdkAPI.activities.linkTransfer("activity-a", "activity-b");
      expect(mockLinkTransfer).toHaveBeenCalledWith("activity-a", "activity-b");

      sdkAPI.activities.unlinkTransfer("activity-a", "activity-b");
      expect(mockUnlinkTransfer).toHaveBeenCalledWith("activity-a", "activity-b");
    });

    it("passes a null transfer pair through to the addon unchanged", async () => {
      const mockGetTransferPair = vi.fn().mockResolvedValue(null);

      const guard = createPermissionGuard("test-addon", [
        {
          category: "activities",
          purpose: "Transfer matching",
          functions: [{ name: "getTransferPair", isDeclared: true, isDetected: false }],
        },
      ]);

      const sdkAPI = createSDKHostAPIBridge(
        {
          getTransferPairForActivity: mockGetTransferPair,
          logError: vi.fn(),
          logInfo: vi.fn(),
          logWarn: vi.fn(),
          logTrace: vi.fn(),
          logDebug: vi.fn(),
        } as unknown as InternalHostAPI,
        "test-addon",
        guard,
      );

      await expect(sdkAPI.activities.getTransferPair("activity-1")).resolves.toBeNull();
    });

    it("rejects a half-specified transfer pair update at compile time", () => {
      const legs = {
        fromAccountId: "acct-a",
        toAccountId: "acct-b",
        activityDate: "2026-01-01",
        sourceAmount: 100,
        destinationAmount: 100,
        sourceCurrency: "USD",
        destinationCurrency: "USD",
      };

      const create: InternalTransferPairRequest = legs;
      const update: InternalTransferPairRequest = {
        ...legs,
        transferOutId: "activity-out",
        transferInId: "activity-in",
      };

      // @ts-expect-error naming one leg without the other matches neither variant
      const partial: InternalTransferPairRequest = { ...legs, transferOutId: "activity-out" };

      expect([create, update, partial]).toHaveLength(3);
    });

    it("denies activities.* transfer methods without the activities permission", () => {
      const guard = createPermissionGuard("test-addon", []);

      const sdkAPI = createSDKHostAPIBridge(
        {
          getTransferPairForActivity: vi.fn(),
          findTransferMatchCandidates: vi.fn(),
          saveInternalTransferPair: vi.fn(),
          linkTransferActivities: vi.fn(),
          unlinkTransferActivities: vi.fn(),
          logError: vi.fn(),
          logInfo: vi.fn(),
          logWarn: vi.fn(),
          logTrace: vi.fn(),
          logDebug: vi.fn(),
        } as unknown as InternalHostAPI,
        "test-addon",
        guard,
      );

      expect(() => sdkAPI.activities.getTransferPair("activity-1")).toThrow(
        "Addon 'test-addon' is not allowed to call activities.getTransferPair",
      );
      expect(() => sdkAPI.activities.linkTransfer("activity-a", "activity-b")).toThrow(
        "Addon 'test-addon' is not allowed to call activities.linkTransfer",
      );
    });
  });

  describe("budgets namespace", () => {
    const budgetsGuard = (...functionNames: string[]) =>
      createPermissionGuard("test-addon", [
        {
          category: "budgets",
          purpose: "Apply an annual plan to monthly budgets",
          functions: functionNames.map((name) => ({ name, isDeclared: true, isDetected: false })),
        },
      ]);
    const loggerMocks = {
      logError: vi.fn(),
      logInfo: vi.fn(),
      logWarn: vi.fn(),
      logTrace: vi.fn(),
      logDebug: vi.fn(),
    };
    const target = (id: string, periodKey: string) => ({
      id,
      periodKey,
      targetType: "category",
      taxonomyId: "spending_categories",
      categoryId: "cat_groceries",
      groupId: null,
      amount: "300",
      createdAt: "2026-01-01T00:00:00Z",
      updatedAt: "2026-01-01T00:00:00Z",
    });

    it("reads groups and one period's targets from the read-only default snapshot", async () => {
      const getBudgetReadonly = vi.fn().mockResolvedValue({
        state: {
          groups: [{ id: "group-needs" }],
          targets: [target("t-default", "default"), target("t-october", "2026-10")],
        },
      });
      const sdkAPI = createSDKHostAPIBridge(
        { getBudgetReadonly, ...loggerMocks } as unknown as InternalHostAPI,
        "test-addon",
        budgetsGuard("getGroups", "getTargets"),
      );

      expect(await sdkAPI.budgets.getGroups()).toEqual([{ id: "group-needs" }]);
      const october = await sdkAPI.budgets.getTargets("2026-10");

      expect(october.map((t) => t.id)).toEqual(["t-october"]);
      // The read-only snapshot never seeds groups, so a read changes nothing.
      expect(getBudgetReadonly).toHaveBeenCalledWith("default");
    });

    it("answers a write-only add-on with the targets it wrote, not the whole period", async () => {
      const storedPeriod = [
        { ...target("t-housing", "2026-10"), categoryId: "cat_housing" },
        { ...target("t-groceries", "2026-10"), categoryId: "cat_groceries" },
        {
          ...target("t-buffer", "2026-10"),
          targetType: "group_buffer",
          taxonomyId: null,
          categoryId: null,
          groupId: "group-needs",
        },
      ];
      const setBudgetTargets = vi.fn().mockResolvedValue(storedPeriod);
      const writeOnly = createSDKHostAPIBridge(
        { setBudgetTargets, ...loggerMocks } as unknown as InternalHostAPI,
        "test-addon",
        budgetsGuard("setTargets"),
      );

      const written = await writeOnly.budgets.setTargets("2026-10", [
        { targetType: "category", categoryId: "cat_housing", amount: 1200 },
        { targetType: "group_buffer", groupId: "group-needs", amount: 50 },
      ]);
      expect(written.map((t) => t.id)).toEqual(["t-housing", "t-buffer"]);
      // An empty batch reads nothing.
      expect(await writeOnly.budgets.setTargets("2026-10", [])).toEqual([]);

      const readWrite = createSDKHostAPIBridge(
        { setBudgetTargets, ...loggerMocks } as unknown as InternalHostAPI,
        "test-addon",
        budgetsGuard("setTargets", "getTargets"),
      );
      expect(await readWrite.budgets.setTargets("2026-10", [])).toHaveLength(3);
    });

    it("writes amounts in exponent form as plain decimals without changing their value", async () => {
      const setBudgetTargets = vi.fn().mockResolvedValue([]);
      const sdkAPI = createSDKHostAPIBridge(
        { setBudgetTargets, ...loggerMocks } as unknown as InternalHostAPI,
        "test-addon",
        budgetsGuard("setTargets"),
      );

      await sdkAPI.budgets.setTargets("2026-10", [
        { targetType: "category", categoryId: "cat_housing", amount: 1e-7 },
        { targetType: "category", categoryId: "cat_groceries", amount: 1.5e-7 },
        // Too small for a fixed number of decimals: still not rounded to "0".
        { targetType: "category", categoryId: "cat_dining", amount: 1e-21 },
        // Stays negative, so the host refuses it instead of storing "-0".
        { targetType: "category", categoryId: "cat_travel", amount: -1e-21 },
        { targetType: "group_buffer", groupId: "group-needs", amount: 1e21 },
        { targetType: "group_buffer", groupId: "group-wants", amount: 12.5 },
        // Exponent-form strings are expanded too; plain decimal strings stay as given.
        { targetType: "group_buffer", groupId: "group-fun", amount: "1e-7" },
        { targetType: "group_buffer", groupId: "group-gifts", amount: "2.5E+3" },
        { targetType: "group_buffer", groupId: "group-home", amount: "450.50" },
        { targetType: "group_buffer", groupId: "group-misc", amount: ".1e-7" },
        // The same value either way; the host drops the zero past its precision.
        { targetType: "group_buffer", groupId: "group-a", amount: "1.0e-28" },
        { targetType: "group_buffer", groupId: "group-b", amount: "1e-28" },
      ]);

      const [, sent] = setBudgetTargets.mock.calls[0];
      expect(sent.map((target: { amount: string }) => target.amount)).toEqual([
        "0.0000001",
        "0.00000015",
        "0.000000000000000000001",
        "-0.000000000000000000001",
        "1000000000000000000000",
        "12.5",
        "0.0000001",
        "2500",
        "450.50",
        "0.00000001",
        `0.${"0".repeat(27)}10`,
        `0.${"0".repeat(27)}1`,
      ]);
    });

    it("maps setTargets inputs to decimal strings with the spending taxonomy by default", async () => {
      const setBudgetTargets = vi.fn().mockResolvedValue([]);
      const sdkAPI = createSDKHostAPIBridge(
        { setBudgetTargets, ...loggerMocks } as unknown as InternalHostAPI,
        "test-addon",
        budgetsGuard("setTargets"),
      );

      await sdkAPI.budgets.setTargets("2026-10", [
        { targetType: "category", categoryId: "cat_housing", amount: 1200 },
        {
          targetType: "category",
          categoryId: "cat_groceries",
          taxonomyId: "spending_categories",
          amount: "450.5",
        },
        { targetType: "group_buffer", groupId: "group-needs", amount: 50 },
      ]);

      expect(setBudgetTargets).toHaveBeenCalledWith("2026-10", [
        {
          targetType: "category",
          taxonomyId: null,
          categoryId: "cat_housing",
          amount: "1200",
        },
        {
          targetType: "category",
          taxonomyId: "spending_categories",
          categoryId: "cat_groceries",
          amount: "450.5",
        },
        { targetType: "group_buffer", groupId: "group-needs", amount: "50" },
      ]);
    });

    it.each([
      ["an unknown target type", { targetType: "unsupported", categoryId: "c", amount: 1 }],
      ["an array amount", { targetType: "category", categoryId: "c", amount: ["1200"] }],
      ["a non-finite amount", { targetType: "category", categoryId: "c", amount: Number.NaN }],
      ["a missing category id", { targetType: "category", amount: 1 }],
      ["a missing group id", { targetType: "group_buffer", amount: 1 }],
      [
        "a category target that also has a group id",
        { targetType: "category", categoryId: "c", groupId: "group-needs", amount: 1 },
      ],
      [
        "a group buffer that also has a category id",
        { targetType: "group_buffer", groupId: "group-needs", categoryId: "c", amount: 1 },
      ],
      [
        "a group buffer that also has a taxonomy id",
        {
          targetType: "group_buffer",
          groupId: "group-needs",
          taxonomyId: "spending_categories",
          amount: 1,
        },
      ],
    ])("rejects setTargets with %s and sends nothing", async (_, bad) => {
      const setBudgetTargets = vi.fn().mockResolvedValue([]);
      const sdkAPI = createSDKHostAPIBridge(
        { setBudgetTargets, ...loggerMocks } as unknown as InternalHostAPI,
        "test-addon",
        budgetsGuard("setTargets"),
      );

      await expect(
        sdkAPI.budgets.setTargets("2026-10", [
          { targetType: "category", categoryId: "cat_housing", amount: 1200 },
          bad as never,
        ]),
      ).rejects.toThrow();
      expect(setBudgetTargets).not.toHaveBeenCalled();
    });

    it("accepts null fields of the other target type, as getTargets returns them", async () => {
      const setBudgetTargets = vi.fn().mockResolvedValue([]);
      const sdkAPI = createSDKHostAPIBridge(
        { setBudgetTargets, ...loggerMocks } as unknown as InternalHostAPI,
        "test-addon",
        budgetsGuard("setTargets"),
      );

      // A target read back from getTargets type-checks as an input as it is.
      const readBack: SDKBudgetTarget = {
        ...target("t-october", "2026-10"),
        targetType: "category",
        amount: "320",
      };
      await sdkAPI.budgets.setTargets("2026-10", [
        readBack,
        {
          targetType: "group_buffer",
          groupId: "group-needs",
          taxonomyId: null,
          categoryId: null,
          amount: 50,
        } as never,
      ]);

      expect(setBudgetTargets).toHaveBeenCalledWith("2026-10", [
        {
          targetType: "category",
          taxonomyId: "spending_categories",
          categoryId: "cat_groceries",
          amount: "320",
        },
        { targetType: "group_buffer", groupId: "group-needs", amount: "50" },
      ]);
    });

    it("forwards deleteTargets with its period", async () => {
      const deleteBudgetTargets = vi.fn().mockResolvedValue(undefined);
      const sdkAPI = createSDKHostAPIBridge(
        { deleteBudgetTargets, ...loggerMocks } as unknown as InternalHostAPI,
        "test-addon",
        budgetsGuard("deleteTargets"),
      );

      await sdkAPI.budgets.deleteTargets("2026-10", ["t-october"]);

      expect(deleteBudgetTargets).toHaveBeenCalledWith("2026-10", ["t-october"]);
    });

    it("denies budget writes without the budgets permission", () => {
      const setBudgetTargets = vi.fn();
      const spendingOnly = createPermissionGuard("test-addon", [
        {
          category: "spending",
          purpose: "Read reports",
          functions: [{ name: "getReport", isDeclared: true, isDetected: false }],
        },
      ]);
      const sdkAPI = createSDKHostAPIBridge(
        { setBudgetTargets, ...loggerMocks } as unknown as InternalHostAPI,
        "test-addon",
        spendingOnly,
      );

      expect(() => sdkAPI.budgets.setTargets("2026-10", [])).toThrow(
        "Addon 'test-addon' is not allowed to call budgets.setTargets",
      );
      // A read-only grant does not cover writes either.
      const readOnly = createSDKHostAPIBridge(
        { setBudgetTargets, ...loggerMocks } as unknown as InternalHostAPI,
        "test-addon",
        budgetsGuard("getGroups", "getTargets"),
      );
      expect(() => readOnly.budgets.setTargets("2026-10", [])).toThrow(
        "Addon 'test-addon' is not allowed to call budgets.setTargets",
      );
      expect(setBudgetTargets).not.toHaveBeenCalled();
    });

    it("registers the budgets permission category with a high risk level", () => {
      const category = getPermissionCategory("budgets");
      expect(category?.riskLevel).toBe("high");
      expect(category?.functions).toEqual([
        "upsertBudgetTarget",
        "getGroups",
        "getTargets",
        "setTargets",
        "deleteTargets",
      ]);
    });
  });

  describe("spending namespace", () => {
    const spendingGuard = (functionName: string) =>
      createPermissionGuard("test-addon", [
        {
          category: "spending",
          purpose: "Categorize transactions",
          functions: [{ name: functionName, isDeclared: true, isDetected: false }],
        },
      ]);
    const loggerMocks = {
      logError: vi.fn(),
      logInfo: vi.fn(),
      logWarn: vi.fn(),
      logTrace: vi.fn(),
      logDebug: vi.fn(),
    };
    const savedRule = {
      id: "will-be-overwritten",
      name: "Groceries",
      pattern: "SUPERMARKET",
      matchType: "contains",
      taxonomyId: "spending_categories",
      categoryId: "cat_groceries",
      activityType: "WITHDRAWAL",
      accountId: "account-1",
      priority: 0,
      isGlobal: false,
      createdAt: "2026-01-01T00:00:00Z",
      updatedAt: "2026-01-01T00:00:00Z",
    };

    it("saveRule calls the atomic upsert with a stable, addon-scoped id and kind mapped to a taxonomyId", async () => {
      const expectedId = await deriveRuleId("test-addon", "pattern-1");
      const mockUpsert = vi.fn().mockResolvedValue({ ...savedRule, id: expectedId });

      const sdkAPI = createSDKHostAPIBridge(
        { upsertCategorizationRule: mockUpsert, ...loggerMocks } as unknown as InternalHostAPI,
        "test-addon",
        spendingGuard("saveRule"),
      );

      const result = await sdkAPI.spending.saveRule({
        ruleKey: "pattern-1",
        name: "Groceries",
        pattern: "SUPERMARKET",
        kind: "expense",
        categoryId: "cat_groceries",
        activityType: "WITHDRAWAL",
        accountId: "account-1",
      });

      expect(mockUpsert).toHaveBeenCalledWith({
        id: expectedId,
        name: "Groceries",
        pattern: "SUPERMARKET",
        matchType: "contains",
        taxonomyId: "spending_categories",
        categoryId: "cat_groceries",
        activityType: "WITHDRAWAL",
        isGlobal: false,
        accountId: "account-1",
        priority: 0,
      });
      expect(result).toEqual(
        expect.objectContaining({ id: expectedId, kind: "expense", categoryId: "cat_groceries" }),
      );
    });

    it("rejects an unsupported category kind before saving a rule", async () => {
      const mockUpsert = vi.fn();
      const sdkAPI = createSDKHostAPIBridge(
        { upsertCategorizationRule: mockUpsert, ...loggerMocks } as unknown as InternalHostAPI,
        "test-addon",
        spendingGuard("saveRule"),
      );

      await expect(
        sdkAPI.spending.saveRule({
          ruleKey: "pattern-1",
          name: "Groceries",
          pattern: "SUPERMARKET",
          kind: "unsupported" as never,
          categoryId: "cat_groceries",
        }),
      ).rejects.toThrow("Unsupported spend category kind 'unsupported'");
      expect(mockUpsert).not.toHaveBeenCalled();
    });

    it("scopes different addons to different rule ids for the same ruleKey", async () => {
      const idA = await deriveRuleId("addon-a", "pattern-1");
      const idB = await deriveRuleId("addon-b", "pattern-1");
      expect(idA).not.toBe(idB);
    });

    it("deleteRule calls through directly without probing via list first", async () => {
      const expectedId = await deriveRuleId("test-addon", "pattern-1");
      const mockDelete = vi.fn().mockResolvedValue(undefined);

      const sdkAPI = createSDKHostAPIBridge(
        { deleteCategorizationRuleById: mockDelete, ...loggerMocks } as unknown as InternalHostAPI,
        "test-addon",
        spendingGuard("deleteRule"),
      );

      await sdkAPI.spending.deleteRule("pattern-1");

      expect(mockDelete).toHaveBeenCalledWith(expectedId);
    });

    it("getRules returns only this addon's rules, converted to kind + categoryId", async () => {
      const ownId = await deriveRuleId("test-addon", "pattern-1");
      const otherAddonId = await deriveRuleId("other-addon", "pattern-1");
      const mockList = vi.fn().mockResolvedValue([
        { ...savedRule, id: ownId },
        { ...savedRule, id: otherAddonId },
        // A rule the user changed to match a payee, which the SDK cannot show.
        {
          ...savedRule,
          id: `${ownId}-payee`,
          matchType: "payee",
          pattern: "",
          matchPayeeId: "payee-1",
        },
        // A non-addon rule (e.g. from Wealthfolio's own rules UI) — excluded by prefix.
        { ...savedRule, id: "manual-rule" },
      ]);

      const sdkAPI = createSDKHostAPIBridge(
        { listCategorizationRules: mockList, ...loggerMocks } as unknown as InternalHostAPI,
        "test-addon",
        spendingGuard("getRules"),
      );

      const rules = await sdkAPI.spending.getRules();

      expect(rules).toEqual([expect.objectContaining({ id: ownId, kind: "expense" })]);
    });

    it("rerunRules defaults to true (only-uncategorized) when called with no argument", async () => {
      const mockRerun = vi.fn().mockResolvedValue(3);
      const sdkAPI = createSDKHostAPIBridge(
        {
          rerunCategorizationRulesForAddon: mockRerun,
          ...loggerMocks,
        } as unknown as InternalHostAPI,
        "test-addon",
        spendingGuard("rerunRules"),
      );

      await expect(sdkAPI.spending.rerunRules()).resolves.toBe(3);

      expect(mockRerun).toHaveBeenCalledWith(true);
    });

    it("guards and forwards aggregate reports with the spending permission", async () => {
      const getSpendingReport = vi.fn().mockResolvedValue({ current: { outflow: 120 } });
      const sdkAPI = createSDKHostAPIBridge(
        { getSpendingReport, ...loggerMocks } as unknown as InternalHostAPI,
        "test-addon",
        spendingGuard("getReport"),
      );
      const request = {
        startDate: "2026-01-01T00:00:00Z",
        endDate: "2026-01-31T23:59:59Z",
      };

      await sdkAPI.spending.getReport(request);

      expect(getSpendingReport).toHaveBeenCalledWith(request);
    });

    it("denies reports to addons with only existing categorization permissions", () => {
      const getSpendingReport = vi.fn();
      const sdkAPI = createSDKHostAPIBridge(
        { getSpendingReport, ...loggerMocks } as unknown as InternalHostAPI,
        "test-addon",
        spendingGuard("getRules"),
      );

      expect(() =>
        sdkAPI.spending.getReport({
          startDate: "2026-01-01T00:00:00Z",
          endDate: "2026-01-31T23:59:59Z",
        }),
      ).toThrow("Addon 'test-addon' is not allowed to call spending.getReport");
      expect(getSpendingReport).not.toHaveBeenCalled();
    });

    it("requires transaction-history permission for cash activity search", async () => {
      const searchCashActivities = vi.fn().mockResolvedValue({ items: [], totalCount: 0 });
      const request = {
        startDate: "2026-01-01T00:00:00Z",
        endDate: "2026-01-31T23:59:59Z",
        limit: 100,
      };
      const spendingOnlyAPI = createSDKHostAPIBridge(
        { searchCashActivities, ...loggerMocks } as unknown as InternalHostAPI,
        "test-addon",
        spendingGuard("searchCashActivities"),
      );

      expect(() => spendingOnlyAPI.spending.searchCashActivities(request)).toThrow(
        "Addon 'test-addon' is not allowed to call activities.searchCashActivities",
      );

      expect(searchCashActivities).not.toHaveBeenCalled();

      const activityGuard = createPermissionGuard("test-addon", [
        {
          category: "activities",
          purpose: "Read categorized transactions",
          functions: [{ name: "searchCashActivities", isDeclared: true, isDetected: false }],
        },
      ]);
      const sdkAPI = createSDKHostAPIBridge(
        { searchCashActivities, ...loggerMocks } as unknown as InternalHostAPI,
        "test-addon",
        activityGuard,
      );

      await sdkAPI.spending.searchCashActivities(request);

      expect(searchCashActivities).toHaveBeenCalledWith(request);
    });

    it("enforces the spending permission category", () => {
      const guard = createPermissionGuard("test-addon", []);
      const sdkAPI = createSDKHostAPIBridge(
        { getSpendCategories: vi.fn(), ...loggerMocks } as unknown as InternalHostAPI,
        "test-addon",
        guard,
      );

      expect(() => sdkAPI.spending.getCategories()).toThrow(
        "Addon 'test-addon' is not allowed to call spending.getCategories",
      );
    });

    it("registers the spending permission category with a medium risk level", () => {
      const category = getPermissionCategory("spending");
      expect(category?.riskLevel).toBe("medium");
      expect(category?.functions).toEqual(
        expect.arrayContaining([
          "isEnabled",
          "getReport",
          "getCategories",
          "getRules",
          "saveRule",
          "deleteRule",
          "rerunRules",
        ]),
      );
      expect(getPermissionCategory("activities")?.riskLevel).toBe("high");
      expect(getPermissionCategory("activities")?.functions).toContain("searchCashActivities");
    });
  });
});

describe("Spending integration grant separation", () => {
  const declared = (category: string, names: string[]) => [
    {
      category,
      purpose: "Synthetic test",
      functions: names.map((name) => ({ name, isDeclared: true, isDetected: false })),
    },
  ];
  it("old Spending grants cannot write categories, events or budgets", () => {
    const internal = {
      assignSpendingCategory: vi.fn(),
      unassignSpendingCategory: vi.fn(),
      setSpendingEvent: vi.fn(),
      upsertBudgetTarget: vi.fn(),
    };
    const api = createSDKHostAPIBridge(
      internal as unknown as InternalHostAPI,
      "test",
      createPermissionGuard(
        "test",
        declared("spending", [
          "getReport",
          "getRules",
          "saveRule",
          "rerunRules",
          "assignCategory",
          "setEvent",
          "upsertBudgetTarget",
        ]),
      ),
    );
    expect(() => api.spending.assignCategory("a", "expense", "c")).toThrow(
      "activities.assignCategory",
    );
    expect(() => api.spending.unassignCategory("a", "expense")).toThrow(
      "activities.unassignCategory",
    );
    expect(() => api.spending.setEvent("a", null)).toThrow("activities.setEvent");
    expect(() =>
      api.spending.upsertBudgetTarget({
        periodKey: "default",
        targetType: "category",
        taxonomyId: "spending_categories",
        categoryId: "c",
        amount: "100",
      }),
    ).toThrow("budgets.upsertBudgetTarget");
    for (const method of Object.values(internal)) expect(method).not.toHaveBeenCalled();
  });
  it("maps taxonomy-qualified metadata writes only after explicit function grants", async () => {
    const internal = {
      assignSpendingCategory: vi.fn().mockResolvedValue({}),
      unassignSpendingCategory: vi.fn().mockResolvedValue(undefined),
      setSpendingEvent: vi.fn().mockResolvedValue({}),
    };
    const api = createSDKHostAPIBridge(
      internal as unknown as InternalHostAPI,
      "test",
      createPermissionGuard(
        "test",
        declared("activities", ["assignCategory", "unassignCategory", "setEvent"]),
      ),
    );
    await api.spending.assignCategory("a", "saving", "c");
    expect(internal.assignSpendingCategory).toHaveBeenCalledWith("a", "savings_categories", "c");
    await api.spending.unassignCategory("a", "income");
    expect(internal.unassignSpendingCategory).toHaveBeenCalledWith("a", "income_sources");
    await api.spending.setEvent("a", null);
    expect(internal.setSpendingEvent).toHaveBeenCalledWith("a", null);
    expect(getPermissionCategory("activities")?.riskLevel).toBe("high");
    expect(getPermissionCategory("budgets")?.riskLevel).toBe("high");
  });
  it("budget grants neither grant organization nor require it", async () => {
    const internal = {
      upsertBudgetTarget: vi.fn().mockResolvedValue({}),
      assignSpendingCategory: vi.fn(),
    };
    const api = createSDKHostAPIBridge(
      internal as unknown as InternalHostAPI,
      "test",
      createPermissionGuard("test", declared("budgets", ["upsertBudgetTarget"])),
    );
    const target = {
      periodKey: "2026-10",
      targetType: "group_buffer" as const,
      groupId: "g",
      amount: "20.25",
    };
    await api.spending.upsertBudgetTarget(target, "2026-10");
    expect(internal.upsertBudgetTarget).toHaveBeenCalledWith(target, "2026-10");
    expect(() => api.spending.assignCategory("a", "expense", "c")).toThrow(
      "activities.assignCategory",
    );
  });
});

describe("addon activity update payload boundary", () => {
  it("forwards description-only edits without adding notes", async () => {
    const updateActivity = vi.fn();
    const saveActivities = vi.fn();
    const api = createSDKHostAPIBridge({
      updateActivity,
      saveActivities,
    } as unknown as InternalHostAPI);
    const update = {
      id: "a",
      accountId: "account",
      activityType: "DEPOSIT",
      activityDate: "2026-04-01",
      currency: "USD",
      description: "Corrected bank text",
    };
    await api.activities.update(update);
    await api.activities.saveMany({ updates: [update] });
    expect(updateActivity.mock.calls[0][0]).toStrictEqual(update);
    expect(saveActivities.mock.calls[0][0]).toStrictEqual({ updates: [update] });
  });

  it.each(["update", "array", "object"] as const)(
    "does not forward native controls through %s with only that method granted",
    async (shape) => {
      const updateActivity = vi.fn().mockResolvedValue({ id: "a" });
      const saveActivities = vi.fn().mockResolvedValue({ updated: [] });
      const unlinkTransferActivities = vi.fn();
      const method = shape === "update" ? "update" : "saveMany";
      const guard = createPermissionGuard("limited-addon", [
        {
          category: "activities",
          purpose: "Edit transactions",
          functions: [{ name: method, isDeclared: true, isDetected: false }],
        },
      ]);
      const api = createSDKHostAPIBridge(
        { updateActivity, saveActivities, unlinkTransferActivities } as unknown as InternalHostAPI,
        "limited-addon",
        guard,
      );
      const input = {
        id: "a",
        accountId: "account",
        activityType: "TRANSFER_OUT",
        activityDate: "2026-04-01",
        currency: "USD",
        amount: "25",
        comment: "Edited",
        notes: "Legacy alias",
        description: "Rewritten statement text",
        asset: {},
        metadata: { flow: { is_external: true } },
        unlinkTransferPairId: "b",
        splitReview: [],
        futureNativeControl: true,
      };
      expect(() => api.activities.unlinkTransfer("a", "b")).toThrow("activities.unlinkTransfer");
      if (shape === "update") await api.activities.update(input);
      else if (shape === "array") await api.activities.saveMany([input] as never);
      else {
        const request = {
          updates: [input],
          creates: [],
          deleteIds: [],
          futureNativeBatchControl: true,
        };
        await api.activities.saveMany(request);
      }
      const forwarded =
        shape === "update"
          ? updateActivity.mock.calls[0][0]
          : saveActivities.mock.calls[0][0].updates[0];
      expect(forwarded).toEqual({
        id: "a",
        accountId: "account",
        activityType: "TRANSFER_OUT",
        activityDate: "2026-04-01",
        currency: "USD",
        amount: "25",
        comment: "Edited",
        notes: "Legacy alias",
        description: "Rewritten statement text",
        asset: {},
        metadata: { flow: { is_external: true } },
      });
      if (shape !== "update") {
        expect(saveActivities.mock.calls[0][0]).toEqual(
          shape === "array"
            ? { updates: [forwarded] }
            : { updates: [forwarded], creates: [], deleteIds: [] },
        );
      }
      expect(input.unlinkTransferPairId).toBe("b");
      expect(unlinkTransferActivities).not.toHaveBeenCalled();
    },
  );
});

describe("addon import rows", () => {
  it("keeps an addon's source record IDs and metadata under its own id", async () => {
    const checkActivitiesImport = vi.fn(({ activities }: { activities: object[] }) =>
      Promise.resolve(activities.map((row) => ({ ...row, isValid: true }))),
    );
    const importActivities = vi.fn(({ activities }: { activities: object[] }) =>
      Promise.resolve({
        activities,
        importRunId: "run-1",
        summary: { imported: activities.length },
      }),
    );
    const api = createSDKHostAPIBridge(
      { checkActivitiesImport, importActivities } as unknown as InternalHostAPI,
      "statement-importer",
    );
    const base = { accountId: "account", activityType: "BUY", isDraft: false, isValid: false };
    const rows = [
      { ...base, sourceRecordId: " folio-1/7 ", metadata: { folio: "1" } },
      { ...base, sourceRecordId: "  ", comment: "No ID" },
      { ...base, comment: "Absent fields" },
      { ...base, sourceRecordId: null, metadata: null, comment: "Null fields" },
      { ...base, sourceRecordId: "empty-details", metadata: {} },
      { ...base, sourceRecordId: "card-9", description: "CARD 1234 COFFEE", payee: "Coffee Club" },
    ];

    const checked = await api.activities.checkImport(rows as never);
    const sent = [
      {
        ...base,
        sourceRecordId: "addon:statement-importer:folio-1/7",
        metadata: { addons: { "statement-importer": { folio: "1" } } },
      },
      { ...base, comment: "No ID" },
      { ...base, comment: "Absent fields" },
      { ...base, comment: "Null fields" },
      {
        ...base,
        sourceRecordId: "addon:statement-importer:empty-details",
        metadata: { addons: { "statement-importer": {} } },
      },
      {
        ...base,
        sourceRecordId: "addon:statement-importer:card-9",
        description: "CARD 1234 COFFEE",
        payee: "Coffee Club",
      },
    ];
    expect(checkActivitiesImport.mock.calls[0][0].activities).toEqual(sent);
    expect(checked).toEqual([
      { ...base, isValid: true, sourceRecordId: "folio-1/7", metadata: { folio: "1" } },
      { ...base, isValid: true, comment: "No ID" },
      { ...base, isValid: true, comment: "Absent fields" },
      { ...base, isValid: true, comment: "Null fields" },
      { ...base, isValid: true, sourceRecordId: "empty-details", metadata: {} },
      {
        ...base,
        isValid: true,
        sourceRecordId: "card-9",
        description: "CARD 1234 COFFEE",
        payee: "Coffee Club",
      },
    ]);

    const result = await api.activities.import(checked);
    expect(importActivities.mock.calls[0][0].activities).toEqual(
      sent.map((row) => ({ ...row, isValid: true })),
    );
    expect(result.activities).toEqual(checked);
    expect(result.importRunId).toBe("run-1");
  });
});

it("preserves SDK update values, legacy aliases, and bulk create/delete requests", async () => {
  const updateActivity = vi.fn().mockResolvedValue({ id: "a" });
  const saveActivities = vi.fn().mockResolvedValue({ updated: [] });
  const createActivity = vi.fn().mockResolvedValue({ id: "c" });
  const api = createSDKHostAPIBridge(
    { updateActivity, saveActivities, createActivity } as unknown as InternalHostAPI,
    "addon",
    createPermissionGuard("addon", [
      {
        category: "activities",
        purpose: "Manage transactions",
        functions: ["create", "update", "saveMany"].map((name) => ({
          name,
          isDeclared: true,
          isDetected: false,
        })),
      },
    ]),
  );
  const update = {
    id: "a",
    accountId: "account",
    activityType: "BUY",
    activityDate: new Date("2026-04-01T12:00:00Z"),
    currency: "EUR",
    sourceGroupId: "legacy-group",
    symbol: { symbol: "IBM" },
    subtype: null,
    quantity: "1.234567890123456789",
    unitPrice: "10",
    amount: null,
    fee: 0,
    tax: null,
    fxRate: "1.1",
    needsReview: true,
    status: "POSTED" as const,
    comment: "Comment",
    notes: "Legacy notes",
    metadata: { original: "value" },
  };
  await api.activities.update(update);
  expect(updateActivity).toHaveBeenCalledExactlyOnceWith(update);
  const creates = [
    {
      accountId: "account",
      activityType: "DEPOSIT" as const,
      activityDate: "2026-04-01",
      currency: "USD",
      amount: "5",
      description: "CARD 1234 COFFEE CLUB",
      payee: "Coffee Club",
    },
  ];
  await api.activities.saveMany({ creates, deleteIds: ["old"] });
  expect(saveActivities).toHaveBeenCalledExactlyOnceWith({ creates, deleteIds: ["old"] });
  // Literal values, so a bridge that dropped them from the shared object fails.
  expect(saveActivities.mock.calls[0][0].creates[0]).toMatchObject({
    description: "CARD 1234 COFFEE CLUB",
    payee: "Coffee Club",
  });
  await api.activities.create({ ...creates[0] });
  expect(createActivity.mock.calls[0][0]).toMatchObject({
    description: "CARD 1234 COFFEE CLUB",
    payee: "Coffee Club",
  });
});

describe("allocationTargets namespace", () => {
  const allocationGuard = (...functionNames: string[]) =>
    createPermissionGuard("test-addon", [
      {
        category: "allocation-targets",
        purpose: "Read allocation targets",
        functions: functionNames.map((name) => ({ name, isDeclared: true, isDetected: false })),
      },
    ]);
  const loggerMocks = {
    logError: vi.fn(),
    logInfo: vi.fn(),
    logWarn: vi.fn(),
    logTrace: vi.fn(),
    logDebug: vi.fn(),
  };
  const target = (id: string, archivedAt: string | null = null) => ({
    id,
    name: `Target ${id}`,
    scopeType: "account",
    scopeId: "account-1",
    taxonomyId: "asset_classes",
    triggerType: "threshold",
    driftBandBps: 500,
    bandType: "hybrid",
    relativeFactorBps: 2000,
    rebalanceGoal: "exact_target",
    minTradeAmount: "0",
    wholeSharesOnly: false,
    allowSells: true,
    maxTurnoverBps: null,
    createdAt: "2026-01-01T00:00:00Z",
    updatedAt: "2026-01-02T00:00:00Z",
    archivedAt,
  });
  const weight = (targetId: string, categoryId: string, targetBps: number) => ({
    id: `${targetId}-${categoryId}`,
    targetId,
    taxonomyId: "asset_classes",
    categoryId,
    targetBps,
    isLocked: false,
    isRequired: true,
    createdAt: "2026-01-01T00:00:00Z",
    updatedAt: "2026-01-01T00:00:00Z",
  });
  const category = (id: string, key: string, name: string) => ({
    id,
    taxonomyId: "asset_classes",
    parentId: null,
    name,
    key,
    color: "#000000",
    sortOrder: 0,
    createdAt: "2026-01-01T00:00:00Z",
    updatedAt: "2026-01-01T00:00:00Z",
  });
  const driftReport = {
    targetId: "t1",
    scopeType: "account",
    scopeId: "account-1",
    totalValue: 1000,
    baseCurrency: "USD",
    maxDriftBps: 300,
    outOfBandCount: 0,
    deployableCash: 25,
    holdings: null,
    rows: [
      {
        categoryId: "cat-growth",
        categoryName: "Growth",
        color: "#123456",
        currentBps: 7300,
        targetBps: 7000,
        driftBps: 300,
        currentValue: 730,
        targetValue: 700,
        valueDelta: -30,
        effectiveBandBps: 500,
        status: "in_band",
        isRequired: true,
        isZeroCurrent: false,
        isCash: false,
      },
    ],
  };

  it("getAll drops archived targets and returns weights with category key and name", async () => {
    const listAllocationTargets = vi
      .fn()
      .mockResolvedValue([target("t1"), target("t2", "2026-02-01T00:00:00Z")]);
    const listAllocationTargetWeights = vi
      .fn()
      .mockResolvedValue([weight("t1", "cat-growth", 7000), weight("t1", "cat-defensive", 3000)]);
    const getTaxonomy = vi.fn().mockResolvedValue({
      taxonomy: { id: "asset_classes" },
      categories: [
        category("cat-growth", "growth", "Growth"),
        category("cat-defensive", "defensive", "Defensive"),
        category("cat-unused", "reserve", "Reserve"),
      ],
    });
    const sdkAPI = createSDKHostAPIBridge(
      {
        listAllocationTargets,
        listAllocationTargetWeights,
        getTaxonomy,
        ...loggerMocks,
      } as unknown as InternalHostAPI,
      "test-addon",
      allocationGuard("getAll"),
    );

    const targets = await sdkAPI.allocationTargets.getAll();

    expect(listAllocationTargetWeights).toHaveBeenCalledTimes(1);
    expect(listAllocationTargetWeights).toHaveBeenCalledWith("t1");
    expect(getTaxonomy).toHaveBeenCalledTimes(1);
    expect(targets).toEqual([
      {
        id: "t1",
        name: "Target t1",
        scopeType: "account",
        scopeId: "account-1",
        taxonomyId: "asset_classes",
        driftBandBps: 500,
        bandType: "hybrid",
        relativeFactorBps: 2000,
        allowSells: true,
        wholeSharesOnly: false,
        minTradeAmount: "0",
        maxTurnoverBps: null,
        weights: [
          {
            categoryId: "cat-growth",
            categoryKey: "growth",
            categoryName: "Growth",
            targetBps: 7000,
          },
          {
            categoryId: "cat-defensive",
            categoryKey: "defensive",
            categoryName: "Defensive",
            targetBps: 3000,
          },
        ],
        createdAt: "2026-01-01T00:00:00Z",
        updatedAt: "2026-01-02T00:00:00Z",
      },
    ]);
  });

  it("getDrift reads the target's own scope without holdings and maps the rows", async () => {
    const getAllocationTargetDrift = vi.fn().mockResolvedValue(driftReport);
    const sdkAPI = createSDKHostAPIBridge(
      {
        listAllocationTargets: vi.fn().mockResolvedValue([target("t1")]),
        getAllocationTargetDrift,
        ...loggerMocks,
      } as unknown as InternalHostAPI,
      "test-addon",
      allocationGuard("getDrift"),
    );

    const drift = await sdkAPI.allocationTargets.getDrift("t1");

    expect(getAllocationTargetDrift).toHaveBeenCalledWith(
      "t1",
      { type: "all" },
      { includeHoldings: false },
    );
    expect(drift).toEqual({
      targetId: "t1",
      scopeType: "account",
      scopeId: "account-1",
      baseCurrency: "USD",
      totalValue: 1000,
      maxDriftBps: 300,
      outOfBandCount: 0,
      deployableCash: 25,
      rows: [
        {
          categoryId: "cat-growth",
          categoryName: "Growth",
          currentBps: 7300,
          targetBps: 7000,
          driftBps: 300,
          currentValue: 730,
          targetValue: 700,
          valueDelta: -30,
          effectiveBandBps: 500,
          status: "in_band",
          isCash: false,
        },
      ],
    });
  });

  it("getDrift returns null for an unknown or archived target without computing drift", async () => {
    const getAllocationTargetDrift = vi.fn();
    const sdkAPI = createSDKHostAPIBridge(
      {
        listAllocationTargets: vi
          .fn()
          .mockResolvedValue([target("archived", "2026-02-01T00:00:00Z")]),
        getAllocationTargetDrift,
        ...loggerMocks,
      } as unknown as InternalHostAPI,
      "test-addon",
      allocationGuard("getDrift"),
    );

    await expect(sdkAPI.allocationTargets.getDrift("archived")).resolves.toBeNull();
    await expect(sdkAPI.allocationTargets.getDrift("missing")).resolves.toBeNull();
    expect(getAllocationTargetDrift).not.toHaveBeenCalled();
  });

  it("requires a grant for each function, and portfolio grants do not cover it", () => {
    const listAllocationTargets = vi.fn();
    const getAllocationTargetDrift = vi.fn();
    const internal = {
      listAllocationTargets,
      getAllocationTargetDrift,
      ...loggerMocks,
    } as unknown as InternalHostAPI;

    const getAllOnly = createSDKHostAPIBridge(internal, "test-addon", allocationGuard("getAll"));
    expect(() => getAllOnly.allocationTargets.getDrift("t1")).toThrow(
      "Addon 'test-addon' is not allowed to call allocation-targets.getDrift",
    );

    const portfolioOnly = createSDKHostAPIBridge(
      internal,
      "test-addon",
      createPermissionGuard("test-addon", [
        {
          category: "portfolio",
          purpose: "Read holdings",
          functions: [{ name: "getHoldings", isDeclared: true, isDetected: false }],
        },
      ]),
    );
    expect(() => portfolioOnly.allocationTargets.getAll()).toThrow(
      "Addon 'test-addon' is not allowed to call allocation-targets.getAll",
    );
    expect(listAllocationTargets).not.toHaveBeenCalled();
    expect(getAllocationTargetDrift).not.toHaveBeenCalled();
  });

  it("registers a read-only, high-risk allocation-targets permission category", () => {
    const category = getPermissionCategory("allocation-targets");
    expect(category?.riskLevel).toBe("high");
    expect(category?.functions).toEqual(["getAll", "getDrift"]);
    expect(isBaselineCategory("allocation-targets")).toBe(false);
  });
});
