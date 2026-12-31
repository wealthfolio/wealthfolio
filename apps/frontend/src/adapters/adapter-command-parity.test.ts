import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { beforeEach, afterEach, describe, expect, it, vi } from "vitest";

import {
  calculateAllocationWorksheet,
  generateCalculatedAdjustments as generateTauriCalculatedAdjustments,
} from "./tauri";
import { COMMANDS, invoke } from "./web/core";

const { platformInvokeMock } = vi.hoisted(() => ({
  platformInvokeMock: vi.fn(),
}));

vi.mock("#platform", () => ({ invoke: platformInvokeMock }));

const currentDir = path.dirname(fileURLToPath(import.meta.url));
const frontendSrcDir = path.resolve(currentDir, "..");
const repoRoot = path.resolve(currentDir, "../../../..");

const INVOKE_COMMAND_RE = /invoke(?:<[^>]+>)?\(\s*['"`]([a-zA-Z0-9_]+)['"`]/g;
const TAURI_REGISTERED_COMMAND_RE = /commands::[a-z_]+::([a-zA-Z0-9_]+)/g;
const RUNTIME_EXPORT_RE =
  /^export\s+(?:const|async\s+function|function|class|enum)\s+([a-zA-Z_$][\w$]*)/gm;
const NAMED_REEXPORT_RE = /export\s*\{([^{}]*)\}\s*from\s*["']([^"']+)["']/g;

// Adapter tests exercise transport behavior inside an admitted profile.
beforeEach(async () => {
  const { installProfileSession } = await import("@/features/profiles/session");
  installProfileSession({ profileId: "test-profile", scopeId: "test-scope" });
});

afterEach(() => {
  vi.unstubAllGlobals();
});

function collectSourceFiles(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const entryPath = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      return collectSourceFiles(entryPath);
    }
    return /\.(ts|tsx)$/.test(entry.name) && !entry.name.endsWith(".test.ts") ? [entryPath] : [];
  });
}

/**
 * Collect all `features/*\/adapters/*.ts` files. Feature-local adapters call
 * `invoke(...)` and must round-trip through both the Tauri command registry
 * and the web COMMANDS dispatch.
 */
function collectFeatureAdapterFiles(): string[] {
  const featuresDir = path.join(frontendSrcDir, "features");
  const featureEntries = readdirSync(featuresDir, { withFileTypes: true });
  return featureEntries.flatMap((feature) => {
    if (!feature.isDirectory()) return [];
    const adaptersDir = path.join(featuresDir, feature.name, "adapters");
    try {
      return collectSourceFiles(adaptersDir);
    } catch {
      return [];
    }
  });
}

function collectInvokedCommands(files: string[]): Map<string, string[]> {
  const commands = new Map<string, string[]>();

  for (const file of files) {
    const source = readFileSync(file, "utf8");
    for (const match of source.matchAll(INVOKE_COMMAND_RE)) {
      const command = match[1];
      const relativePath = path.relative(repoRoot, file);
      const existingFiles = commands.get(command) ?? [];
      if (!existingFiles.includes(relativePath)) {
        existingFiles.push(relativePath);
      }
      commands.set(command, existingFiles);
    }
  }

  return commands;
}

function collectRegisteredTauriCommands(): Set<string> {
  const source = readFileSync(path.join(repoRoot, "apps/tauri/src/lib.rs"), "utf8");
  return new Set([...source.matchAll(TAURI_REGISTERED_COMMAND_RE)].map((match) => match[1]));
}

function collectRuntimeExports(file: string): Set<string> {
  const source = readFileSync(file, "utf8");
  return new Set([...source.matchAll(RUNTIME_EXPORT_RE)].map((match) => match[1]));
}

function collectNamedReexports(
  file: string,
  modulePath: string,
): { hasStar: boolean; names: Set<string> } {
  const source = readFileSync(file, "utf8");
  const names = new Set<string>();
  let hasStar = false;

  for (const match of source.matchAll(NAMED_REEXPORT_RE)) {
    if (match[2] !== modulePath) continue;

    for (const rawName of match[1].split(",")) {
      const name = rawName
        .trim()
        .split(/\s+as\s+/)[0]
        ?.trim();
      if (name) names.add(name);
    }
  }

  if (
    source.includes(`export * from "${modulePath}"`) ||
    source.includes(`export * from '${modulePath}'`)
  ) {
    hasStar = true;
  }

  return { hasStar, names };
}

describe("calculated worksheet transport", () => {
  it("previews a position total without assigning an account in either runtime", async () => {
    const mock = stubFetch({});
    platformInvokeMock
      .mockReset()
      .mockImplementation((command: string, payload?: Record<string, unknown>) =>
        invoke(command, payload),
      );
    await calculateAllocationWorksheet(
      "target-1",
      { trackedCashToUse: 1000, externalContribution: {} },
      [
        {
          lineId: "position:vti:preview",
          assetId: "vti",
          direction: "increase",
          inputMode: "amount",
          value: 1000,
        },
      ],
      ["acc-1", "acc-2"],
      { type: "all" },
    );
    const { body } = lastCall(mock);
    const request = JSON.parse(body as string) as { lines: unknown[] };
    expect(request.lines).toEqual([
      {
        lineId: "position:vti:preview",
        assetId: "vti",
        direction: "increase",
        inputMode: "amount",
        value: 1000,
      },
    ]);
  });
  it("keeps an empty eligible selection instead of dropping it", async () => {
    // §4.1: selecting no eligible security is a valid state. Dropping the empty
    // list would silently turn it into "every recorded security".
    const mock = stubFetch({});
    platformInvokeMock
      .mockReset()
      .mockImplementation((command: string, payload?: Record<string, unknown>) =>
        invoke(command, payload),
      );

    await generateTauriCalculatedAdjustments(
      "target-1",
      "rebalance",
      "current_holding_proportions",
      { trackedCashToUse: 0, externalContribution: {} },
      ["acc-1"],
      { type: "all" },
      [],
    );

    const { body } = lastCall(mock);
    const parsed = JSON.parse(body as string) as { eligibleAssetIds?: unknown };
    expect(parsed.eligibleAssetIds).toEqual([]);
  });

  it("sends external cash keyed by the account it would arrive in", async () => {
    const mock = stubFetch({});
    platformInvokeMock
      .mockReset()
      .mockImplementation((command: string, payload?: Record<string, unknown>) =>
        invoke(command, payload),
      );

    await generateTauriCalculatedAdjustments(
      "target-1",
      "invest_cash",
      "current_holding_proportions",
      { trackedCashToUse: 250, externalContribution: { "acc-1": 1000, "acc-2": 500 } },
      ["acc-1", "acc-2"],
      { type: "all" },
    );

    const parsed = JSON.parse(lastCall(mock).body as string) as {
      cash: unknown;
      selectedAccountIds?: unknown;
      eligibleAssetIds?: unknown;
    };
    expect(parsed.cash).toEqual({
      trackedCashToUse: 250,
      externalContribution: { "acc-1": 1000, "acc-2": 500 },
    });
    expect(parsed.selectedAccountIds).toEqual(["acc-1", "acc-2"]);
    expect(parsed).not.toHaveProperty("eligibleAssetIds");
  });
});

describe("adapter command parity", () => {
  it("routes detailed rule reruns without changing the numeric legacy response", async () => {
    const summary = { matched: 1, changed: 0, incompatible: 1 };
    const mock = stubFetch(summary);
    expect(
      await invoke("rerun_categorization_rules_detailed", { onlyUncategorized: false }),
    ).toEqual(summary);
    expect(lastCall(mock)).toEqual({
      url: "/api/v1/spending/rules/rerun/detailed",
      method: "POST",
      body: JSON.stringify({ onlyUncategorized: false }),
    });

    stubFetch(1);
    expect(await invoke("rerun_categorization_rules", { onlyUncategorized: true })).toBe(1);
  });

  it("reads several payees' matching in one request", async () => {
    const mock = stubFetch({});
    await invoke("get_payees_matching", { ids: ["payee/one", "payee-two"] });
    expect(lastCall(mock)).toEqual({
      url: "/api/v1/spending/payees/matching",
      method: "POST",
      body: JSON.stringify({ ids: ["payee/one", "payee-two"] }),
    });
  });

  it("links and unlinks a liability through the server's link-liability route", async () => {
    const url = "/api/v1/alternative-assets/loan%2Fone/link-liability";

    const link = stubFetch(null);
    await invoke("link_liability", {
      liabilityId: "loan/one",
      request: { targetAssetId: "home" },
    });
    expect(lastCall(link)).toEqual({
      url,
      method: "POST",
      body: JSON.stringify({ targetAssetId: "home" }),
    });

    const unlink = stubFetch(null);
    await invoke("unlink_liability", { liabilityId: "loan/one" });
    expect(lastCall(unlink)).toMatchObject({ url, method: "DELETE" });
  });

  it("registers every command reachable from the web adapter", () => {
    const files = [
      ...collectSourceFiles(path.join(frontendSrcDir, "adapters/shared")),
      ...collectSourceFiles(path.join(frontendSrcDir, "adapters/web")),
      ...collectFeatureAdapterFiles(),
    ];
    const invokedCommands = collectInvokedCommands(files);

    const missing = [...invokedCommands.entries()]
      .filter(([command]) => COMMANDS[command] === undefined)
      .map(([command, files]) => `${command}: ${files.join(", ")}`)
      .sort();

    expect(missing).toEqual([]);
  });

  it("registers every command reachable from the Tauri adapter", () => {
    const files = [
      ...collectSourceFiles(path.join(frontendSrcDir, "adapters/shared")),
      ...collectSourceFiles(path.join(frontendSrcDir, "adapters/tauri")),
      ...collectFeatureAdapterFiles(),
    ];
    const invokedCommands = collectInvokedCommands(files);
    const registeredCommands = collectRegisteredTauriCommands();

    const missing = [...invokedCommands.entries()]
      .filter(([command]) => !registeredCommands.has(command))
      .map(([command, files]) => `${command}: ${files.join(", ")}`)
      .sort();

    expect(missing).toEqual([]);
  });

  it("re-exports shared runtime commands from the web adapter barrel", () => {
    const sharedDir = path.join(frontendSrcDir, "adapters/shared");
    const webIndexFile = path.join(frontendSrcDir, "adapters/web/index.ts");
    const missing = readdirSync(sharedDir, { withFileTypes: true })
      .filter(
        (entry) => entry.isFile() && entry.name.endsWith(".ts") && entry.name !== "platform.ts",
      )
      .flatMap((entry) => {
        const moduleName = entry.name.replace(/\.ts$/, "");
        const sharedExports = collectRuntimeExports(path.join(sharedDir, entry.name));
        const webReexports = collectNamedReexports(webIndexFile, `../shared/${moduleName}`);

        if (webReexports.hasStar) return [];

        return [...sharedExports]
          .filter((name) => !webReexports.names.has(name))
          .map((name) => `${moduleName}.${name}`);
      })
      .sort();

    expect(missing).toEqual([]);
  });

  it("preserves explicit Connect rebind confirmation in the web request", async () => {
    const fetchMock = vi.fn<typeof fetch>().mockResolvedValue(
      new Response("null", {
        status: 200,
        headers: { "Content-Type": "application/json" },
      }),
    );
    vi.stubGlobal("fetch", fetchMock);
    await invoke("store_sync_session", { refreshToken: "candidate", confirmRebind: true });
    const [url, init] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(url).toBe("/api/v1/connect/session");
    expect(JSON.parse(init.body as string)).toEqual({
      refreshToken: "candidate",
      confirmRebind: true,
    });
  });

  it("routes allocation drilldown requests with all required filters", async () => {
    const response = new Response(JSON.stringify({ holdings: [] }), {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });
    const fetchMock = vi.fn<typeof fetch>().mockResolvedValue(response);
    vi.stubGlobal("fetch", fetchMock);

    await invoke("get_holdings_by_allocation", {
      filter: { type: "all" },
      taxonomyId: "asset_classes",
      categoryId: "EQUITY",
    });

    const [url, init] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(url).toBe("/api/v1/allocations/holdings/query");
    expect(init.method).toBe("POST");
    expect(JSON.parse(init.body as string)).toEqual({
      filter: { type: "all" },
      taxonomyId: "asset_classes",
      categoryId: "EQUITY",
    });
  });

  it("routes realized sales with the scope and both period bounds", async () => {
    const fetchMock = stubFetch({ currency: "USD", sales: [] });

    await invoke("get_realized_sales", {
      filter: { type: "portfolio", portfolioId: "retirement" },
      startDate: "2025-12-08",
      endDate: "2026-12-08",
    });

    const { url, method, body } = lastCall(fetchMock);
    expect(url).toBe("/api/v1/performance/realized-sales");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({
      filter: { type: "portfolio", portfolioId: "retirement" },
      startDate: "2025-12-08",
      endDate: "2026-12-08",
    });
  });

  it("routes historical exchange-rate batches with the request payload", async () => {
    const response = new Response(JSON.stringify([]), {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });
    const fetchMock = vi.fn<typeof fetch>().mockResolvedValue(response);
    vi.stubGlobal("fetch", fetchMock);
    const request = {
      pairs: [{ fromCurrency: "USD", toCurrency: "EUR", date: "2026-05-18" }],
    };

    await invoke("get_exchange_rates_for_dates", { request });

    const [url, init] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(url).toBe("/api/v1/exchange-rates/historical");
    expect(init.method).toBe("POST");
    expect(JSON.parse(init.body as string)).toEqual(request);
  });
});

// ─── Scope routing coverage ───────────────────────────────────────────────────

function stubFetch(body: unknown = []) {
  const res = new Response(JSON.stringify(body), {
    status: 200,
    headers: { "Content-Type": "application/json" },
  });
  const mock = vi.fn<typeof fetch>().mockResolvedValue(res);
  vi.stubGlobal("fetch", mock);
  return mock;
}

function lastCall(mock: ReturnType<typeof stubFetch>) {
  const [url, init] = mock.mock.calls[0] as [string, RequestInit];
  return { url, method: (init as RequestInit & { method: string }).method, body: init.body };
}

describe("cloud backup action transport", () => {
  it.each([
    { action: "status" },
    { action: "runtimeStatus" },
    { action: "enable", confirmed: true },
    { action: "recover", code: "test-recovery-code" },
  ])("sends the $action operation with profile admission", async (operation) => {
    const mock = stubFetch();
    await invoke("cloud_backup_action", { operation });
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/cloud-backups/action");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({ operation });
    const init = mock.mock.calls[0][1]!;
    const headers = new Headers(init.headers);
    expect(headers.get("Content-Type")).toBe("application/json");
    expect(headers.get("x-wf-profile-scope")).toBe("test-scope");
  });
});

describe("cloud backup capture transport", () => {
  it("sends the manual flag as a JSON body", async () => {
    const mock = stubFetch();
    await invoke("cloud_backup_capture", { manual: true });
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/cloud-backups/capture");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({ manual: true });
    expect(new Headers(mock.mock.calls[0][1]!.headers).get("Content-Type")).toBe(
      "application/json",
    );
  });
});

describe("asset-holdings scope routing", () => {
  it("keeps legacy asset reads on the existing GET endpoint", async () => {
    const mock = stubFetch();
    await invoke("get_asset_holdings", { assetId: "asset/one" });
    const { url, method } = lastCall(mock);
    expect(url).toBe("/api/v1/holdings/by-asset?assetId=asset%2Fone");
    expect(method).toBe("GET");
  });

  it.each([
    { type: "all" },
    { type: "account", accountId: "a" },
    { type: "accounts", accountIds: ["a", "b"] },
    { type: "portfolio", portfolioId: "pf" },
  ])("sends scoped asset reads through one POST request: $type", async (filter) => {
    const mock = stubFetch();
    await invoke("get_asset_holdings", { assetId: "cash:USD", filter });
    expect(mock).toHaveBeenCalledTimes(1);
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/holdings/by-asset/query");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({ assetId: "cash:USD", filter });
  });
});

describe("scope-based routing — get_holdings", () => {
  it("all → POST /holdings/query", async () => {
    const mock = stubFetch();
    await invoke("get_holdings", { filter: { type: "all" } });
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/holdings/query");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({ filter: { type: "all" } });
  });

  it("account → GET /holdings?accountId=...", async () => {
    const mock = stubFetch();
    await invoke("get_holdings", { filter: { type: "account", accountId: "acc_1" } });
    const { url, method } = lastCall(mock);
    expect(url).toBe("/api/v1/holdings?accountId=acc_1");
    expect(method).toBe("GET");
  });

  it("portfolio → POST /holdings/query", async () => {
    const mock = stubFetch();
    await invoke("get_holdings", { filter: { type: "portfolio", portfolioId: "pf_1" } });
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/holdings/query");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({
      filter: { type: "portfolio", portfolioId: "pf_1" },
    });
  });

  it("accounts → POST /holdings/query", async () => {
    const mock = stubFetch();
    await invoke("get_holdings", {
      filter: { type: "accounts", accountIds: ["acc_1", "acc_2"] },
    });
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/holdings/query");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({
      filter: { type: "accounts", accountIds: ["acc_1", "acc_2"] },
    });
  });
});

describe("scope-based routing — get_holdings_list", () => {
  it("all → POST /holdings/list/query", async () => {
    const mock = stubFetch();
    await invoke("get_holdings_list", { filter: { type: "all" } });
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/holdings/list/query");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({ filter: { type: "all" } });
  });

  it("account → GET /holdings/list?accountId=...", async () => {
    const mock = stubFetch();
    await invoke("get_holdings_list", { filter: { type: "account", accountId: "acc_1" } });
    const { url, method } = lastCall(mock);
    expect(url).toBe("/api/v1/holdings/list?accountId=acc_1");
    expect(method).toBe("GET");
  });

  it("account with closed positions → GET with includeClosed", async () => {
    const mock = stubFetch();
    await invoke("get_holdings_list", {
      filter: { type: "account", accountId: "acc_1" },
      includeClosed: true,
    });
    const { url, method } = lastCall(mock);
    expect(url).toBe("/api/v1/holdings/list?accountId=acc_1&includeClosed=true");
    expect(method).toBe("GET");
  });

  it("portfolio → POST /holdings/list/query", async () => {
    const mock = stubFetch();
    await invoke("get_holdings_list", { filter: { type: "portfolio", portfolioId: "pf_1" } });
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/holdings/list/query");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({
      filter: { type: "portfolio", portfolioId: "pf_1" },
    });
  });

  it("accounts → POST /holdings/list/query", async () => {
    const mock = stubFetch();
    await invoke("get_holdings_list", {
      filter: { type: "accounts", accountIds: ["acc_1", "acc_2"] },
    });
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/holdings/list/query");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({
      filter: { type: "accounts", accountIds: ["acc_1", "acc_2"] },
    });
  });

  it("all with closed positions → POST with includeClosed", async () => {
    const mock = stubFetch();
    await invoke("get_holdings_list", {
      filter: { type: "all" },
      includeClosed: true,
    });
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/holdings/list/query");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({
      filter: { type: "all" },
      includeClosed: true,
    });
  });
});

describe("scope-based routing — get_portfolio_allocations", () => {
  it("all → POST /allocations/query", async () => {
    const mock = stubFetch();
    await invoke("get_portfolio_allocations", { filter: { type: "all" } });
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/allocations/query");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({ filter: { type: "all" } });
  });

  it("account → GET /allocations?accountId=...", async () => {
    const mock = stubFetch();
    await invoke("get_portfolio_allocations", {
      filter: { type: "account", accountId: "acc_1" },
    });
    const { url, method } = lastCall(mock);
    expect(url).toBe("/api/v1/allocations?accountId=acc_1");
    expect(method).toBe("GET");
  });

  it("portfolio → POST /allocations/query", async () => {
    const mock = stubFetch();
    await invoke("get_portfolio_allocations", {
      filter: { type: "portfolio", portfolioId: "pf_1" },
    });
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/allocations/query");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({
      filter: { type: "portfolio", portfolioId: "pf_1" },
    });
  });

  it("accounts → POST /allocations/query", async () => {
    const mock = stubFetch();
    await invoke("get_portfolio_allocations", {
      filter: { type: "accounts", accountIds: ["acc_1", "acc_2"] },
    });
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/allocations/query");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({
      filter: { type: "accounts", accountIds: ["acc_1", "acc_2"] },
    });
  });
});

describe("scope-based routing — get_holdings_by_allocation", () => {
  const drilldown = { taxonomyId: "asset_classes", categoryId: "EQUITY" };

  it("all → POST /allocations/holdings/query", async () => {
    const mock = stubFetch();
    await invoke("get_holdings_by_allocation", { filter: { type: "all" }, ...drilldown });
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/allocations/holdings/query");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({ filter: { type: "all" }, ...drilldown });
  });

  it("account → GET /allocations/holdings?...", async () => {
    const mock = stubFetch();
    await invoke("get_holdings_by_allocation", {
      filter: { type: "account", accountId: "acc_1" },
      ...drilldown,
    });
    const { url, method } = lastCall(mock);
    expect(url).toBe(
      "/api/v1/allocations/holdings?accountId=acc_1&taxonomyId=asset_classes&categoryId=EQUITY",
    );
    expect(method).toBe("GET");
  });

  it("portfolio → POST /allocations/holdings/query", async () => {
    const mock = stubFetch();
    await invoke("get_holdings_by_allocation", {
      filter: { type: "portfolio", portfolioId: "pf_1" },
      ...drilldown,
    });
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/allocations/holdings/query");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({
      filter: { type: "portfolio", portfolioId: "pf_1" },
      ...drilldown,
    });
  });

  it("accounts → POST /allocations/holdings/query", async () => {
    const mock = stubFetch();
    await invoke("get_holdings_by_allocation", {
      filter: { type: "accounts", accountIds: ["acc_1", "acc_2"] },
      ...drilldown,
    });
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/allocations/holdings/query");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({
      filter: { type: "accounts", accountIds: ["acc_1", "acc_2"] },
      ...drilldown,
    });
  });
});

describe("scope-based routing — get_income_summary", () => {
  it("all → POST /income/summary/query", async () => {
    const mock = stubFetch();
    await invoke("get_income_summary", { filter: { type: "all" } });
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/income/summary/query");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({ filter: { type: "all" } });
  });

  it("account → GET /income/summary?accountId=...", async () => {
    const mock = stubFetch();
    await invoke("get_income_summary", { filter: { type: "account", accountId: "acc_1" } });
    const { url, method } = lastCall(mock);
    expect(url).toBe("/api/v1/income/summary?accountId=acc_1");
    expect(method).toBe("GET");
  });

  it("portfolio → POST /income/summary/query", async () => {
    const mock = stubFetch();
    await invoke("get_income_summary", { filter: { type: "portfolio", portfolioId: "pf_1" } });
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/income/summary/query");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({
      filter: { type: "portfolio", portfolioId: "pf_1" },
    });
  });

  it("accounts → POST /income/summary/query", async () => {
    const mock = stubFetch();
    await invoke("get_income_summary", {
      filter: { type: "accounts", accountIds: ["acc_1", "acc_2"] },
    });
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/income/summary/query");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({
      filter: { type: "accounts", accountIds: ["acc_1", "acc_2"] },
    });
  });
});

describe("scope-based routing — performance filters", () => {
  const commands = [
    { command: "calculate_performance_history", path: "/api/v1/performance/history" },
    { command: "calculate_performance_summary", path: "/api/v1/performance/summary" },
  ] as const;
  const scopes = [
    { name: "all", filter: { type: "all" } },
    { name: "portfolio", filter: { type: "portfolio", portfolioId: "pf_1" } },
    { name: "accounts", filter: { type: "accounts", accountIds: ["acc_1", "acc_2"] } },
  ] as const;

  for (const { command, path } of commands) {
    for (const { name, filter } of scopes) {
      it(`${command} sends ${name} filter`, async () => {
        const mock = stubFetch();
        await invoke(command, {
          itemType: "account",
          itemId: "portfolio:all",
          startDate: "2026-01-01",
          endDate: "2026-01-31",
          trackingMode: "TRANSACTIONS",
          filter,
        });

        const { url, method, body } = lastCall(mock);
        expect(url).toBe(path);
        expect(method).toBe("POST");
        expect(JSON.parse(body as string)).toEqual({
          itemType: "account",
          itemId: "portfolio:all",
          startDate: "2026-01-01",
          endDate: "2026-01-31",
          trackingMode: "TRANSACTIONS",
          filter,
        });
      });
    }
  }

  it("get_performance_summaries sends batch scopes", async () => {
    const mock = stubFetch();
    await invoke("get_performance_summaries", {
      scopes: [{ accountIds: ["acc_2", "acc_1"] }],
      startDate: "2026-01-01",
      endDate: "2026-01-31",
      profile: "summary",
    });

    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/performance/summaries");
    expect(method).toBe("POST");
    expect(JSON.parse(body as string)).toEqual({
      scopes: [{ accountIds: ["acc_2", "acc_1"] }],
      startDate: "2026-01-01",
      endDate: "2026-01-31",
      profile: "summary",
    });
  });
});

describe("agent token permission editing", () => {
  it("uses PATCH with encoded ID and a scope-only request body", async () => {
    const mock = stubFetch({ id: "key/1", scopes: ["holdings:read"] });
    await invoke("update_agent_access_token_scopes", { id: "key/1", scopes: ["holdings:read"] });
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/agent-access/tokens/key%2F1");
    expect(method).toBe("PATCH");
    expect(JSON.parse(body as string)).toEqual({ scopes: ["holdings:read"] });
  });
});

describe("device-authorized brokerage v2 command transport", () => {
  it("routes get_broker_readiness with optional allowSilentUpgrade query", async () => {
    const mock = stubFetch({ readiness: { state: "unconfigured" } });
    await invoke("get_broker_readiness", { allowSilentUpgrade: true });
    expect(lastCall(mock)).toMatchObject({
      url: "/api/v1/connect/brokerage/readiness?allowSilentUpgrade=true",
      method: "GET",
    });
  });

  it("routes remove_broker_connection and update_broker_account_preferences with encoded IDs", async () => {
    const removeMock = stubFetch({ success: true, authorizationId: "auth/1" });
    await invoke("remove_broker_connection", {
      authorizationId: "auth/1",
      operationId: "op-1",
    });
    expect(lastCall(removeMock)).toEqual({
      url: "/api/v1/connect/brokerage/connections/auth%2F1/remove",
      method: "POST",
      body: JSON.stringify({ operationId: "op-1" }),
    });

    const prefsMock = stubFetch({
      accountId: "acc/1",
      authorizationId: "auth-1",
      syncEnabled: false,
    });
    await invoke("update_broker_account_preferences", {
      accountId: "acc/1",
      authorizationId: "auth-1",
      syncEnabled: false,
      operationId: "op-2",
    });
    expect(lastCall(prefsMock)).toEqual({
      url: "/api/v1/connect/brokerage/accounts/acc%2F1/preferences",
      method: "POST",
      body: JSON.stringify({
        authorizationId: "auth-1",
        syncEnabled: false,
        operationId: "op-2",
      }),
    });
  });

  it("routes recoverable and destructive device trust resets to distinct endpoints", async () => {
    const recoverableMock = stubFetch({ success: true, keyVersion: 3 });
    await invoke("reset_device_trust_recoverable", { reason: "rotation" });
    expect(lastCall(recoverableMock)).toEqual({
      url: "/api/v1/sync/team/reset-recoverable",
      method: "POST",
      body: JSON.stringify({ reason: "rotation" }),
    });

    const destructiveMock = stubFetch({ success: true, keyVersion: 3 });
    await invoke("reset_device_trust_destructive", {
      expectedVaultId: "vault-1",
      expectedRootEpoch: 2,
      expectedVaultRevision: 1,
      operationId: "op-3",
    });
    expect(lastCall(destructiveMock)).toEqual({
      url: "/api/v1/sync/team/reset-destructive",
      method: "POST",
      body: JSON.stringify({
        expectedVaultId: "vault-1",
        expectedRootEpoch: 2,
        expectedVaultRevision: 1,
        operationId: "op-3",
      }),
    });
  });

  it("routes broker relink discovery, preview, resolve, and ambiguous-activity commands", async () => {
    const listMock = stubFetch([]);
    await invoke("list_broker_relink_candidates");
    expect(lastCall(listMock)).toMatchObject({
      url: "/api/v1/connect/relink-candidates",
      method: "GET",
    });

    const previewRequest = {
      providerAccountId: "prov-2",
      targetAccountId: "acc-1",
      startDate: "2026-01-01",
    };
    const previewMock = stubFetch({});
    await invoke("preview_broker_relink", { request: previewRequest });
    expect(lastCall(previewMock)).toEqual({
      url: "/api/v1/connect/relink/preview",
      method: "POST",
      body: JSON.stringify(previewRequest),
    });

    const resolveRequest = {
      providerAccountId: "prov-2",
      action: "link_existing",
      targetAccountId: "acc-1",
      reactivateIfArchived: true,
      replaceExistingBinding: false,
      syncAfterResolve: true,
    };
    const resolveMock = stubFetch({});
    await invoke("resolve_broker_relink", { request: resolveRequest });
    expect(lastCall(resolveMock)).toEqual({
      url: "/api/v1/connect/relink/resolve",
      method: "POST",
      body: JSON.stringify(resolveRequest),
    });

    const resolveActRequest = {
      activityId: "draft-1",
      resolution: "discard_duplicate",
    };
    const resolveActMock = stubFetch({});
    await invoke("resolve_ambiguous_relink_activity", { request: resolveActRequest });
    expect(lastCall(resolveActMock)).toEqual({
      url: "/api/v1/connect/relink/resolve-activity",
      method: "POST",
      body: JSON.stringify(resolveActRequest),
    });
  });
});

describe("contribution limit details and exclusions", () => {
  it("fetches details with an encoded limit ID", async () => {
    const mock = stubFetch({});
    await invoke("get_contribution_limit_details", { limitId: "limit/1" });
    expect(lastCall(mock)).toMatchObject({
      url: "/api/v1/limits/limit%2F1/details",
      method: "GET",
    });
  });

  it.each([true, false])("sends an exclusion update with excluded=%s", async (excluded) => {
    const mock = stubFetch({});
    await invoke("set_contribution_activity_excluded", {
      limitId: "limit/1",
      activityId: "activity/1",
      excluded,
    });
    const { url, method, body } = lastCall(mock);
    expect(url).toBe("/api/v1/limits/limit%2F1/activities/activity%2F1");
    expect(method).toBe("PUT");
    expect(JSON.parse(body as string)).toEqual({ excluded });
  });
});
