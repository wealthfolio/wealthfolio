// @vitest-environment jsdom

import type { AccountScope, HostAPI, PerformanceResult, Permission } from "@wealthfolio/addon-sdk";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { invoke } from "#platform";
import { createAddonHostAPI } from "./addons-runtime-context";

vi.mock("#platform", async (importOriginal) => ({
  ...(await importOriginal<typeof import("#platform")>()),
  invoke: vi.fn(),
}));

const permissions: Permission[] = [
  {
    category: "portfolio",
    purpose: "Read portfolio data",
    functions: ["getHoldings", "getIncomeSummary", "getHistoricalValuations"].map((name) => ({
      name,
      isDeclared: true,
      isDetected: true,
    })),
  },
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
    category: "activities",
    purpose: "Search activities",
    functions: [{ name: "search", isDeclared: true, isDetected: true }],
  },
];

describe("add-on portfolio and activity queries", () => {
  const scopes: AccountScope[] = [
    { type: "all" },
    { type: "account", accountId: "account-a" },
    { type: "portfolio", portfolioId: "portfolio-a" },
    { type: "accounts", accountIds: ["account-a", "account-b"] },
  ];

  beforeEach(() => {
    vi.mocked(invoke)
      .mockReset()
      .mockResolvedValue({ data: [], scope: { id: "test-scope" }, risk: {} });
  });

  it.each(scopes)("sends the $type scope through the shared adapters", async (scope) => {
    const api = createAddonHostAPI("test-addon", permissions);
    const startDate = "2026-01-01";
    const endDate = "2026-01-31";
    const query = { itemType: "account", scope, startDate, endDate } as const;

    await api.portfolio.getHoldings(scope);
    await api.portfolio.getIncomeSummary(scope);
    await api.portfolio.getHistoricalValuations(scope, startDate, endDate);
    await api.performance.calculateHistory("account", scope, startDate, endDate);
    await api.performance.calculateSummary(query);

    expect(invoke).toHaveBeenCalledWith("get_holdings", { filter: scope });
    expect(invoke).toHaveBeenCalledWith("get_income_summary", { filter: scope });
    expect(invoke).toHaveBeenCalledWith("get_historical_valuations", {
      filter: scope,
      startDate,
      endDate,
    });
    const performanceArgs = { itemType: "account", itemId: "", filter: scope, startDate, endDate };
    expect(invoke).toHaveBeenCalledWith("calculate_performance_history", performanceArgs);
    expect(invoke).toHaveBeenCalledWith("calculate_performance_summary", performanceArgs);
  });

  it("rejects an empty account list before reaching any adapter command", async () => {
    const api = createAddonHostAPI("test-addon", permissions);
    const scope: AccountScope = { type: "accounts", accountIds: [] };
    const invalidInput = { errorCode: "invalid_input" };

    await expect(api.portfolio.getHoldings(scope)).rejects.toMatchObject(invalidInput);
    await expect(api.portfolio.getIncomeSummary(scope)).rejects.toMatchObject(invalidInput);
    await expect(api.portfolio.getHistoricalValuations(scope)).rejects.toMatchObject(invalidInput);
    await expect(api.performance.calculateHistory("account", scope)).rejects.toMatchObject(
      invalidInput,
    );
    await expect(
      api.performance.calculateSummary({ itemType: "account", scope }),
    ).rejects.toMatchObject(invalidInput);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("preserves string selectors, defaults, and positional performance history", async () => {
    const api = createAddonHostAPI("test-addon", permissions);
    const startDate = "2026-01-01";
    const all = { type: "all" } as const;

    await api.portfolio.getHoldings("TOTAL");
    await api.portfolio.getHoldings("account-a");
    await api.portfolio.getIncomeSummary();
    await api.portfolio.getHistoricalValuations(undefined, startDate);
    await api.portfolio.getHistoricalValuations("account-a", startDate);
    await api.performance.calculateHistory("account", "account-a", startDate);
    const legacySummary = {
      itemType: "account",
      itemId: "account-a",
      startDate,
      scope: all,
    } as const;
    await api.performance.calculateSummary(legacySummary);

    const account = { type: "account", accountId: "account-a" };
    expect(invoke).toHaveBeenCalledWith("get_holdings", { filter: all });
    expect(invoke).toHaveBeenCalledWith("get_holdings", { filter: account });
    expect(invoke).toHaveBeenCalledWith("get_income_summary", { filter: undefined });
    expect(invoke).toHaveBeenCalledWith("get_historical_valuations", { filter: all, startDate });
    expect(invoke).toHaveBeenCalledWith("get_historical_valuations", {
      filter: account,
      startDate,
    });
    const performanceArgs = { itemType: "account", itemId: "account-a", startDate };
    expect(invoke).toHaveBeenCalledWith("calculate_performance_history", performanceArgs);
    expect(invoke).toHaveBeenCalledWith("calculate_performance_summary", performanceArgs);
  });

  it("keeps the existing symbol performance queries", async () => {
    const api = createAddonHostAPI("test-addon", permissions);

    await api.performance.calculateHistory("symbol", "SPY");
    await api.performance.calculateSummary({ itemType: "symbol", itemId: "SPY" });

    const args = { itemType: "symbol", itemId: "SPY" };
    expect(invoke).toHaveBeenCalledWith("calculate_performance_history", args);
    expect(invoke).toHaveBeenCalledWith("calculate_performance_summary", args);
  });

  it("accepts performance mocks typed against the original signatures", () => {
    const calculateHistory =
      vi.fn<
        (
          itemType: "account" | "symbol",
          itemId: string,
          startDate?: string,
          endDate?: string,
        ) => Promise<PerformanceResult>
      >();
    const calculateSummary =
      vi.fn<
        (args: {
          itemType: "account" | "symbol";
          itemId: string;
          startDate?: string | null;
          endDate?: string | null;
        }) => Promise<PerformanceResult>
      >();
    const mock: Pick<HostAPI["performance"], "calculateHistory" | "calculateSummary"> = {
      calculateHistory,
      calculateSummary,
    };

    void mock.calculateHistory("account", "account-a");
    void mock.calculateSummary({ itemType: "account", itemId: "account-a" });

    const inferredHistory = vi.fn<HostAPI["performance"]["calculateHistory"]>();
    const inferredSummary = vi.fn<HostAPI["performance"]["calculateSummary"]>();
    inferredHistory.mockImplementation((...args) => calculateHistory(...args));
    inferredSummary.mockImplementation((args) => calculateSummary(args));
    void inferredHistory("account", "account-b");
    void inferredSummary({ itemType: "account", itemId: "account-b" });

    expect(calculateHistory).toHaveBeenCalledWith("account", "account-a");
    expect(calculateSummary).toHaveBeenCalledWith({ itemType: "account", itemId: "account-a" });
    expect(calculateHistory).toHaveBeenCalledWith("account", "account-b");
    expect(calculateSummary).toHaveBeenCalledWith({ itemType: "account", itemId: "account-b" });
  });

  it("forwards the activity search filters to the existing search command", async () => {
    const api = createAddonHostAPI("test-addon", permissions);

    await api.activities.search(
      0,
      50,
      {
        accountIds: "account-a",
        activityTypes: ["BUY"],
        symbol: "SPY",
        dateFrom: "2026-01-01",
        dateTo: "2026-01-31",
        instrumentTypes: ["EQUITY"],
        activityIds: "activity-a",
        needsReview: false,
      },
      "",
    );

    expect(invoke).toHaveBeenCalledWith("search_activities", {
      page: 0,
      pageSize: 50,
      accountIdFilter: ["account-a"],
      activityTypeFilter: ["BUY"],
      assetIdKeyword: "SPY",
      dateFrom: "2026-01-01",
      dateTo: "2026-01-31",
      instrumentTypeFilter: ["EQUITY"],
      activityIdFilter: ["activity-a"],
      needsReviewFilter: false,
      sort: { id: "date", desc: true },
    });
  });

  it("enforces the existing permission before sending a typed scope", () => {
    const api = createAddonHostAPI("test-addon", []);

    expect(() => api.portfolio.getHoldings({ type: "all" })).toThrow("portfolio.getHoldings");
    expect(() =>
      api.performance.calculateSummary({ itemType: "account", scope: { type: "all" } }),
    ).toThrow("performance.calculateSummary");
    expect(invoke).not.toHaveBeenCalled();
  });
});
