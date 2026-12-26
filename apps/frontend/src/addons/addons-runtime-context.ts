import type {
  AccountScope,
  AddonContext,
  Permission,
  PerformanceQuery,
  RedirectFlowOptions,
  SidebarItemConfig,
} from "@wealthfolio/addon-sdk";
import { toast } from "sonner";
import { createPermissionGuard, createSDKHostAPIBridge, type PermissionGuard } from "./type-bridge";
import { normalizeAddonExternalUrl } from "./addon-external-url";
import {
  assertAddonExternalUrlConfirmationAvailable,
  requestAddonExternalUrlConfirmation,
} from "./addon-external-url-confirm";
import {
  assertAddonRedirectFlowsAvailable,
  cancelAddonRedirectFlow,
  getAddonRedirectUri,
  normalizeAddonRedirectState,
  releaseAddonRedirectRelay,
  reserveAddonRedirectRelay,
  startAddonRedirectFlow,
} from "./addon-redirect-flow";
import { profileScope } from "@/features/profiles/session";
import { BackendError } from "@/lib/backend-error";
import { LEGACY_PORTFOLIO_ACCOUNT_ID } from "@/lib/constants";
import { getDurableNavItems, getDurableRoutes } from "./contribution-registry";

import {
  logger,
  checkActivitiesImport,
  getAccountImportMapping,
  importActivities,
  saveAccountImportMapping,
  createActivity,
  getActivities,
  saveActivities,
  searchActivities,
  updateActivity,
  createAccount,
  getAccounts,
  getAlternativeHoldings,
  updateAccount,
  addonNetworkRequest,
  getTransferPairForActivity,
  findTransferMatchCandidates,
  saveInternalTransferPair,
  linkTransferActivities,
  unlinkTransferActivities,
} from "@/adapters";
import {
  getAllocationTargetDrift,
  getTaxonomy,
  listAllocationTargets,
  listAllocationTargetWeights,
} from "@/adapters";
import {
  addExchangeRate,
  getExchangeRates,
  getExchangeRatesForDates,
  updateExchangeRate,
  calculateDepositsForLimit,
  createContributionLimit,
  getContributionLimit,
  updateContributionLimit,
} from "@/adapters";
import {
  deleteCategorizationRule,
  getSpendCategories,
  isSpendingEnabled,
  listCategorizationRules,
  rerunCategorizationRules,
  upsertCategorizationRule,
} from "@/adapters";
import {
  searchCashActivities,
  assignActivityCategory,
  unassignActivityCategory,
  setActivityEvent,
} from "@/features/spending/adapters/cash-activities";
import { getSpendingContext } from "@/features/spending/adapters/settings";
import {
  deleteBudgetTargets,
  getBudgetReadonly,
  setBudgetTargets,
  upsertBudgetTarget,
} from "@/features/spending/adapters/budget";
import { listEvents, listEventTypes } from "@/features/spending/adapters/events";
import { getSpendingReport } from "@/features/spending/adapters/reports";
import { QueryKeys } from "@/lib/query-keys";
import { openCsvFileDialog, openFileSaveDialog, openUrlInBrowser } from "@/adapters";
import { createGoal, getGoals, getGoalFunding, saveGoalFunding, updateGoal } from "@/adapters";
import {
  listenFileDrop as listenImportFileDrop,
  listenFileDropCancelled as listenImportFileDropCancelled,
  listenFileDropHover as listenImportFileDropHover,
} from "@/adapters";
import {
  fetchDividends,
  getAssetProfile,
  getMarketDataProviders,
  getQuoteHistory,
  searchTicker,
  syncHistoryQuotes,
  syncMarketData,
  updateQuoteMode,
  updateAssetProfile,
  updateQuote,
} from "@/adapters";
import {
  calculateAccountsSimplePerformance,
  calculatePerformanceHistory,
  calculatePerformanceSummary,
  getHistoricalValuations,
  getHolding,
  getHoldings,
  getIncomeSummary,
  getLatestValuations,
  recalculatePortfolio,
  updatePortfolio,
  getSnapshots,
  getSnapshotByDate,
  saveManualHoldings,
  checkHoldingsImport,
  importHoldingsCsv,
  deleteSnapshot,
} from "@/adapters";
import {
  listenMarketSyncComplete,
  listenMarketSyncStart,
  listenPortfolioUpdateComplete,
  listenPortfolioUpdateError,
  listenPortfolioUpdateStart,
} from "@/adapters";
import {
  deleteAddonSecret,
  getAddonSecret,
  setAddonSecret,
  deleteAddonStorageItem,
  getAddonStorageItem,
  setAddonStorageItem,
  backupDatabase,
  getSettings,
  updateSettings,
} from "@/adapters";

export interface DynamicNavItem {
  icon?: string;
  title: string;
  href: string;
  order: number;
  id: string;
  addonId: string;
}

export interface DynamicRouteEntry {
  path: string;
  href: string;
  addonId: string;
  routeId: string;
  title?: string;
}

interface QueryClientLike {
  invalidateQueries: (opts: { queryKey: string[]; exact?: boolean }) => unknown;
  refetchQueries: (opts: { queryKey: string[]; exact?: boolean }) => unknown;
}

const dynamicNavItems = new Map<string, DynamicNavItem>();
const dynamicRoutes = new Map<string, DynamicRouteEntry>();
const claimedRouteNamespaces = new Map<string, string>();
// Maps each installed add-on's owned namespaces (id + slug) to the single
// add-on id that owns it. Populated from the installed-addon registry before
// any add-on loads, so a namespace that is a peer's identity stays reserved for
// that peer even if it hasn't loaded yet — a malicious add-on that loads first
// cannot squat it. Exact-id ownership wins over slug ownership, so a bare-id
// add-on ("foo") and a suffixed peer ("foo-addon") can't co-own the "foo" slug.
const installedNamespaceOwners = new Map<string, string>();
const disableCallbacks = new Map<string, Set<() => void>>();
const navigationUpdateListeners = new Set<() => void>();
const ADDON_ID_SUFFIX = "-addon";

let hostNavigate: ((route: string) => void) | undefined;
let hostQueryClient: QueryClientLike | undefined;

function navigateWithoutReload(route: string) {
  const targetUrl = new URL(route, window.location.href);
  if (targetUrl.origin !== window.location.origin) {
    console.warn(`Blocked addon navigation to external URL: ${route}`);
    return;
  }

  const normalizedRoute = `${targetUrl.pathname}${targetUrl.search}${targetUrl.hash}`;
  window.history.pushState(null, "", normalizedRoute);
  const popStateEvent =
    typeof PopStateEvent === "function" ? new PopStateEvent("popstate") : new Event("popstate");
  window.dispatchEvent(popStateEvent);
}

export function setAddonNavigationHandler(navigate: (route: string) => void) {
  hostNavigate = navigate;
}

export function clearAddonNavigationHandler(navigate: (route: string) => void) {
  if (hostNavigate === navigate) {
    hostNavigate = undefined;
  }
}

export function setAddonQueryClient(queryClient: QueryClientLike) {
  hostQueryClient = queryClient;
}

// Targets feed the Budget and Insights pages and the report rollups, so an
// add-on's write refreshes the same views as the host's own target edits.
function refreshBudgetViews() {
  for (const key of [
    QueryKeys.SPENDING_BUDGET,
    QueryKeys.SPENDING_REPORT,
    QueryKeys.SPENDING_INSIGHT,
  ]) {
    hostQueryClient?.invalidateQueries({ queryKey: [key] });
  }
}

/**
 * Registers the identities of all installed add-ons so their route namespaces
 * are reserved regardless of load order. Call before loading add-ons (and on
 * reload) with every installed add-on id.
 */
export function setInstalledAddonIds(addonIds: string[]) {
  installedNamespaceOwners.clear();
  // Pass 1: exact-id namespaces take precedence.
  for (const addonId of addonIds) {
    const idNamespace = cleanRouteNamespace(addonId);
    if (idNamespace && !installedNamespaceOwners.has(idNamespace)) {
      installedNamespaceOwners.set(idNamespace, addonId);
    }
  }
  // Pass 2: slug namespaces, only where no exact id already claimed them.
  for (const addonId of addonIds) {
    for (const namespace of getOwnedAddonRouteNamespaces(addonId)) {
      if (!installedNamespaceOwners.has(namespace)) {
        installedNamespaceOwners.set(namespace, addonId);
      }
    }
  }
}

function notifyNavigationUpdate() {
  navigationUpdateListeners.forEach((listener) => listener());
}

// False until the first add-on load finishes (success or failure). Until then
// an unmatched add-on path may still gain its route, so it is not yet a 404.
let initialAddonLoadSettled = false;

export function isInitialAddonLoadSettled() {
  return initialAddonLoadSettled;
}

export function markInitialAddonLoadSettled() {
  if (initialAddonLoadSettled) {
    return;
  }
  initialAddonLoadSettled = true;
  notifyNavigationUpdate();
}

export function scopedKey(addonId: string, id: string) {
  return `${addonId}:${id}`;
}

export function cleanRoutePath(path: string) {
  const routeOnly = path.trim().split(/[?#]/, 1)[0] ?? "";
  const withSlash = routeOnly.startsWith("/") ? routeOnly : `/${routeOnly}`;
  return withSlash.length > 1 && withSlash.endsWith("/") ? withSlash.slice(0, -1) : withSlash;
}

export function toRouterPath(href: string) {
  return href.replace(/^\/+/, "");
}

function cleanRouteNamespace(namespace: string) {
  // Lowercased so ownership/reservation checks match the router's
  // case-insensitive path matching (blocks "/addon/MyAddon" vs "/addon/myaddon"
  // squatting). Only used for namespace identity, never for the stored href.
  return namespace
    .trim()
    .replace(/^\/+|\/+$/g, "")
    .toLowerCase();
}

function getOwnedAddonRouteNamespaces(addonId: string) {
  const cleanAddonId = cleanRouteNamespace(addonId);
  const addonSlug = cleanAddonId.endsWith(ADDON_ID_SUFFIX)
    ? cleanAddonId.slice(0, -ADDON_ID_SUFFIX.length)
    : cleanAddonId;
  return Array.from(new Set([cleanAddonId, addonSlug].filter(Boolean)));
}

function isPathWithinRoutePrefix(path: string, prefix: string) {
  const href = cleanRoutePath(path);
  const cleanPrefix = cleanRoutePath(prefix);
  return href === cleanPrefix || href.startsWith(`${cleanPrefix}/`);
}

function getRequestedRouteNamespace(path: string) {
  const match = /^\/addons?\/([^/]+)(?:\/|$)/.exec(cleanRoutePath(path));
  return match ? cleanRouteNamespace(match[1]) : undefined;
}

function isAddonRouteNamespaceAllowed(addonId: string, path: string) {
  const namespace = getRequestedRouteNamespace(path);
  if (!namespace) {
    return false;
  }
  // A namespace that is a known installed add-on's identity (id or slug) is
  // reserved for its single owner, resolved regardless of load order — this is
  // what blocks route squatting between installed peers.
  const reservedOwner = installedNamespaceOwners.get(namespace);
  if (reservedOwner !== undefined) {
    return reservedOwner === addonId;
  }
  // Fallback when the installed registry hasn't been populated (dev servers,
  // tests): an add-on may always register under its own id/slug.
  if (getOwnedAddonRouteNamespaces(addonId).includes(namespace)) {
    return true;
  }
  // Id-shaped namespaces stay reserved for the add-on with that id. Anything
  // else is first-come-first-served: published add-ons register custom route
  // namespaces (e.g. goal-progress-tracker-addon uses
  // /addon/investment-target-tracker), so requiring an id match breaks them.
  if (namespace.endsWith(ADDON_ID_SUFFIX)) {
    return false;
  }
  const claimedBy = claimedRouteNamespaces.get(namespace);
  return claimedBy === undefined || claimedBy === addonId;
}

function claimRouteNamespace(addonId: string, path: string) {
  const namespace = getRequestedRouteNamespace(path);
  if (namespace && !claimedRouteNamespaces.has(namespace)) {
    claimedRouteNamespaces.set(namespace, addonId);
  }
}

function hasRegisteredAddonNavPrefix(addonId: string, path: string) {
  return Array.from(dynamicNavItems.values()).some(
    (item) => item.addonId === addonId && isPathWithinRoutePrefix(path, item.href),
  );
}

export function isAddonRoutePathAllowed(addonId: string, path: string) {
  return isAddonRouteNamespaceAllowed(addonId, path);
}

export function registerAddonNavItem(addonId: string, cfg: SidebarItemConfig) {
  const itemId = String(cfg.id || "").trim();
  const label = String(cfg.label || "").trim();
  if (!itemId || !label) {
    throw new Error("Addon sidebar items require a non-empty id and label");
  }

  const href = cleanRoutePath(cfg.route || `/addon/${addonId}`);
  if (!isAddonRoutePathAllowed(addonId, href)) {
    throw new Error(`Addon '${addonId}' cannot register sidebar route '${href}'`);
  }

  claimRouteNamespace(addonId, href);
  dynamicNavItems.set(scopedKey(addonId, itemId), {
    addonId,
    href,
    icon: typeof cfg.icon === "string" ? cfg.icon : undefined,
    id: scopedKey(addonId, itemId),
    order: typeof cfg.order === "number" ? cfg.order : 999,
    title: label,
  });
  notifyNavigationUpdate();
}

export function removeAddonNavItem(addonId: string, itemId: string) {
  dynamicNavItems.delete(scopedKey(addonId, itemId));
  notifyNavigationUpdate();
}

export function registerAddonRoute(
  addonId: string,
  route: { path: string; routeId: string; title?: string },
) {
  const routeId = String(route.routeId || "").trim();
  if (!routeId) {
    throw new Error("Addon routes require a non-empty routeId");
  }

  const href = cleanRoutePath(route.path);
  if (!isAddonRoutePathAllowed(addonId, href) && !hasRegisteredAddonNavPrefix(addonId, href)) {
    throw new Error(`Addon '${addonId}' cannot register route '${href}'`);
  }

  claimRouteNamespace(addonId, href);
  dynamicRoutes.set(scopedKey(addonId, routeId), {
    addonId,
    href,
    path: toRouterPath(href),
    routeId,
    title: route.title,
  });
  notifyNavigationUpdate();
}

export function removeAddonRoute(addonId: string, routeId: string) {
  dynamicRoutes.delete(scopedKey(addonId, routeId));
  notifyNavigationUpdate();
}

export function clearAddonRegistrations(addonId: string) {
  let changed = false;

  for (const [namespace, owner] of claimedRouteNamespaces) {
    if (owner === addonId) {
      claimedRouteNamespaces.delete(namespace);
    }
  }

  for (const [key, item] of dynamicNavItems) {
    if (item.addonId === addonId) {
      dynamicNavItems.delete(key);
      changed = true;
    }
  }

  for (const [key, route] of dynamicRoutes) {
    if (route.addonId === addonId) {
      dynamicRoutes.delete(key);
      changed = true;
    }
  }

  const callbacks = disableCallbacks.get(addonId);
  if (callbacks) {
    callbacks.forEach((cb) => {
      try {
        cb();
      } catch (error) {
        console.error("Error in addon disable callback:", error);
      }
    });
    disableCallbacks.delete(addonId);
  }

  if (changed) {
    notifyNavigationUpdate();
  }
}

export function getDynamicNavItems() {
  // Merge durable (manifest-contributed) items with transient runtime
  // registrations. Both are keyed by the scoped id (`addonId:linkId`, where a
  // link id defaults to its route id); per RFC A2 a runtime registration whose
  // id duplicates a durable contribution is ignored (durable wins), so we seed
  // transient first and let durable override.
  const merged = new Map<string, DynamicNavItem>();
  for (const item of dynamicNavItems.values()) {
    merged.set(item.id, item);
  }
  for (const item of getDurableNavItems()) {
    merged.set(item.id, item);
  }
  return Array.from(merged.values()).sort((a, b) => a.order - b.order);
}

export function getDynamicRoutes() {
  // Same durable-wins merge as nav items, keyed by `addonId:routeId` (== the
  // contributed route id per RFC A2).
  const merged = new Map<string, DynamicRouteEntry>();
  for (const route of dynamicRoutes.values()) {
    merged.set(scopedKey(route.addonId, route.routeId), route);
  }
  for (const route of getDurableRoutes()) {
    merged.set(scopedKey(route.addonId, route.routeId), route);
  }
  return Array.from(merged.values()).sort((a, b) => a.path.localeCompare(b.path));
}

export function subscribeToNavigationUpdates(callback: () => void) {
  navigationUpdateListeners.add(callback);
  return () => navigationUpdateListeners.delete(callback);
}

export function triggerNavigationUpdate() {
  notifyNavigationUpdate();
}

export function triggerAllDisableCallbacks() {
  Array.from(disableCallbacks.keys()).forEach(clearAddonRegistrations);
  dynamicNavItems.clear();
  dynamicRoutes.clear();
  notifyNavigationUpdate();
}

function createAddonScopedSecrets(addonId: string, guard: PermissionGuard) {
  return {
    set: async (key: string, value: string): Promise<void> => {
      guard.assertCanUse("secrets", "set");
      return setAddonSecret(addonId, key, value);
    },
    get: async (key: string): Promise<string | null> => {
      guard.assertCanUse("secrets", "get");
      return getAddonSecret(addonId, key);
    },
    delete: async (key: string): Promise<void> => {
      guard.assertCanUse("secrets", "delete");
      return deleteAddonSecret(addonId, key);
    },
  };
}

// Storage is a baseline (implicit) capability — no permission guard, mirroring
// the way secrets is scoped per addon but without a consent category.
function createAddonScopedStorage(addonId: string) {
  return {
    get: async (key: string): Promise<string | null> => getAddonStorageItem(addonId, key),
    set: async (key: string, value: string): Promise<void> =>
      setAddonStorageItem(addonId, key, value),
    delete: async (key: string): Promise<void> => deleteAddonStorageItem(addonId, key),
  };
}

interface AddonHostAPIOptions {
  /** Name shown to the user when the addon asks to open a page. */
  addonName?: string;
  approvedNetworkHosts?: readonly string[];
}

// Installed manifests hold hosts as the core normalizes them; a dev manifest
// holds them as written. Answer both the same way.
function normalizeApprovedHosts(hosts: readonly string[]): string[] {
  const normalized = hosts
    .map((host) => host.trim().replace(/\.+$/, "").toLowerCase())
    .filter((host) => host.length > 0);
  return [...new Set(normalized)].sort();
}

function checkedAccountScope<T extends AccountScope | undefined>(scope: T): T {
  if (
    scope?.type === "accounts" &&
    (!Array.isArray(scope.accountIds) || !scope.accountIds.length)
  ) {
    throw new BackendError("invalid_input");
  }
  return scope;
}

function performanceItemId(
  itemType: PerformanceQuery["itemType"],
  itemId: string | undefined,
  scope?: AccountScope,
): string {
  if (typeof itemId === "string") return itemId;
  // Both runtimes require the field, but resolve scoped account queries from the scope.
  if (itemType === "account" && scope) return "";
  throw new Error("Performance item ID is required");
}

export function createAddonHostAPI(
  addonId: string,
  permissions?: Permission[],
  { addonName, approvedNetworkHosts = [] }: AddonHostAPIOptions = {},
): AddonContext["api"] {
  const permissionGuard = createPermissionGuard(addonId, permissions);
  const baseAPI = createSDKHostAPIBridge(
    {
      getHoldings: async (scope) => {
        if (scope === LEGACY_PORTFOLIO_ACCOUNT_ID) return getHoldings({ type: "all" });
        return getHoldings(
          typeof scope === "string"
            ? { type: "account", accountId: scope }
            : checkedAccountScope(scope),
        );
      },
      getActivities,
      getAccounts,
      getAlternativeHoldings,

      listAllocationTargets,
      listAllocationTargetWeights,
      getAllocationTargetDrift,
      getTaxonomy,

      getExchangeRates,
      updateExchangeRate,
      addExchangeRate,
      getExchangeRatesForDates,

      isSpendingEnabled,
      getSpendingContext,
      getBudgetReadonly,
      upsertBudgetTarget,
      listSpendingEvents: listEvents,
      listSpendingEventTypes: listEventTypes,
      assignSpendingCategory: assignActivityCategory,
      unassignSpendingCategory: unassignActivityCategory,
      setSpendingEvent: setActivityEvent,
      searchCashActivities,
      getSpendingReport,
      getSpendCategories,
      listCategorizationRules,
      upsertCategorizationRule,
      deleteCategorizationRuleById: deleteCategorizationRule,
      rerunCategorizationRulesForAddon: rerunCategorizationRules,

      setBudgetTargets: async (periodKey, targets) => {
        const saved = await setBudgetTargets(periodKey, targets);
        refreshBudgetViews();
        return saved;
      },
      deleteBudgetTargets: async (periodKey, ids) => {
        await deleteBudgetTargets(periodKey, ids);
        refreshBudgetViews();
      },

      getContributionLimit,
      createContributionLimit,
      updateContributionLimit,
      calculateDepositsForLimit,

      getGoals,
      createGoal,
      updateGoal,
      getGoalFunding,
      saveGoalFunding,

      searchTicker,
      fetchDividends,
      syncHistoryQuotes,
      getAssetProfile,
      updateAssetProfile,
      updateQuoteMode,
      updateQuote,
      syncMarketData,
      getQuoteHistory,
      getMarketDataProviders,

      updatePortfolio,
      recalculatePortfolio,
      getIncomeSummary: async (scope) => getIncomeSummary(checkedAccountScope(scope)),
      getHistoricalValuations: async (scope, startDate, endDate) => {
        const filter: AccountScope | undefined =
          typeof scope === "string"
            ? scope
              ? { type: "account", accountId: scope }
              : undefined
            : scope;
        return getHistoricalValuations(checkedAccountScope(filter), startDate, endDate);
      },
      getLatestValuations,
      calculatePerformanceHistory: async (
        itemType: PerformanceQuery["itemType"],
        itemIdOrScope: string | AccountScope,
        startDate?: string,
        endDate?: string,
        trackingMode?: Parameters<typeof calculatePerformanceHistory>[4],
        filter?: AccountScope,
      ) => {
        if (typeof itemIdOrScope === "string") {
          return calculatePerformanceHistory(
            itemType,
            itemIdOrScope,
            startDate,
            endDate,
            trackingMode,
            checkedAccountScope(filter),
          );
        }
        return calculatePerformanceHistory(
          itemType,
          performanceItemId(itemType, undefined, itemIdOrScope),
          startDate,
          endDate,
          trackingMode,
          checkedAccountScope(itemIdOrScope),
        );
      },
      calculatePerformanceSummary: async ({
        scope,
        filter,
        ...query
      }: PerformanceQuery & { filter?: AccountScope }) => {
        const accountScope = typeof query.itemId === "string" ? filter : scope;
        return calculatePerformanceSummary({
          ...query,
          itemId: performanceItemId(query.itemType, query.itemId, scope),
          filter: checkedAccountScope(accountScope),
        });
      },
      calculateAccountsSimplePerformance,
      getHolding,

      getSettings,
      updateSettings,
      backupDatabase,

      createAccount,
      updateAccount,

      searchActivities,
      createActivity,
      updateActivity,
      saveActivities,

      getTransferPairForActivity,
      findTransferMatchCandidates,
      saveInternalTransferPair,
      linkTransferActivities,
      unlinkTransferActivities,

      openCsvFileDialog,
      openFileSaveDialog,

      listenImportFileDropHover,
      listenImportFileDrop,
      listenImportFileDropCancelled,

      listenPortfolioUpdateStart,
      listenPortfolioUpdateComplete,
      listenPortfolioUpdateError,
      listenMarketSyncStart,
      listenMarketSyncComplete,

      importActivities,
      checkActivitiesImport,
      getAccountImportMapping,
      saveAccountImportMapping,

      getSnapshots,
      getSnapshotByDate,
      saveManualHoldings,
      checkHoldingsImport,
      importHoldingsCsv,
      deleteSnapshot,

      logError: logger.error,
      logInfo: logger.info,
      logWarn: logger.warn,
      logTrace: logger.trace,
      logDebug: logger.debug,

      navigateToRoute: async (route: string) => {
        if (hostNavigate) {
          hostNavigate(route);
        } else {
          navigateWithoutReload(route);
        }
      },
      openExternalUrl: async (url: string) => {
        const normalizedUrl = normalizeAddonExternalUrl(url, approvedNetworkHosts);
        const confirmed = await requestAddonExternalUrlConfirmation({
          addonId,
          addonName: addonName || addonId,
          // `host` keeps a non-default port, so the user sees where the page opens.
          host: new URL(normalizedUrl).host,
        });
        if (!confirmed) {
          throw new Error("The user declined to open the external URL");
        }
        try {
          await openUrlInBrowser(normalizedUrl);
        } catch {
          // Launcher errors can echo the URL, and this message reaches the host log.
          throw new Error("Could not open the external URL");
        }
      },
      getAddonRedirectUri: async () => getAddonRedirectUri(addonId),
      startAddonRedirectFlow: async (options: RedirectFlowOptions) => {
        // Nothing is awaited before the confirmation request, so an addon that
        // stops meanwhile cannot leave a dialog behind (see stopRuntime).
        const { url, state } = (options ?? {}) as Partial<RedirectFlowOptions>;
        const normalizedUrl = normalizeAddonExternalUrl(url, approvedNetworkHosts);
        const expectedState = normalizeAddonRedirectState(state);
        assertAddonRedirectFlowsAvailable();
        // On the web build, the server relay registers while the user reads
        // the dialog, which enables its confirm button only once the relay is
        // ready: the page then opens straight from that click, as popup
        // blockers require, with nothing left to await.
        // Checked first: registering replaces this addon's waiting flow on the
        // server, so a request the dialog would refuse must not register.
        assertAddonExternalUrlConfirmationAvailable();
        const relay = reserveAddonRedirectRelay(addonId, expectedState);
        let confirmed: boolean;
        try {
          confirmed = await requestAddonExternalUrlConfirmation({
            addonId,
            addonName: addonName || addonId,
            host: new URL(normalizedUrl).host,
            returnsResult: true,
            ...(relay && { ready: relay.ready }),
          });
        } catch (error) {
          releaseAddonRedirectRelay(relay);
          throw error;
        }
        if (!confirmed) {
          releaseAddonRedirectRelay(relay);
          throw new Error("The user declined to open the external URL");
        }
        let scopeId: string;
        try {
          scopeId = profileScope();
        } catch {
          releaseAddonRedirectRelay(relay);
          throw new Error("Sign-in results cannot be received right now");
        }
        // Registered before the page opens, so the callback always finds it.
        const result = startAddonRedirectFlow(addonId, expectedState, scopeId, relay);
        // The flow can end while the page is opening, as when the addon stops.
        void result.catch(() => undefined);
        try {
          await openUrlInBrowser(normalizedUrl);
        } catch {
          // A newer call may have replaced this flow while the page was opening.
          cancelAddonRedirectFlow(addonId, result);
          throw new Error("Could not open the external URL");
        }
        return result;
      },

      getQueryClient: () => undefined,
      invalidateQueries: (queryKey: string | string[]) => {
        hostQueryClient?.invalidateQueries({
          queryKey: Array.isArray(queryKey) ? queryKey : [queryKey],
          exact: false,
        });
      },
      refetchQueries: (queryKey: string | string[]) => {
        hostQueryClient?.refetchQueries({
          queryKey: Array.isArray(queryKey) ? queryKey : [queryKey],
          exact: false,
        });
      },

      addonNetworkRequest: (request) => addonNetworkRequest(addonId, request),
      getAddonApprovedHosts: async () => normalizeApprovedHosts(approvedNetworkHosts),

      toastSuccess: (message: string) => toast.success(message),
      toastError: (message: string) => toast.error(message),
      toastWarning: (message: string) => toast.warning(message),
      toastInfo: (message: string) => toast.info(message),
    },
    addonId,
    permissionGuard,
  );

  return {
    ...baseAPI,
    secrets: createAddonScopedSecrets(addonId, permissionGuard),
    storage: createAddonScopedStorage(addonId),
  };
}

export function createAddonContext(addonId: string, permissions?: Permission[]): AddonContext {
  const unavailableAsset = (path: string) =>
    Promise.reject(new Error(`Packaged asset '${path}' is only available in the addon sandbox`));
  return {
    ui: {
      root: document.createElement("div"),
    },
    sidebar: {
      addItem: (cfg) => {
        registerAddonNavItem(addonId, cfg);

        return {
          remove: () => removeAddonNavItem(addonId, cfg.id),
        };
      },
    },
    router: {
      add: (route) => {
        registerAddonRoute(addonId, {
          path: route.path,
          routeId: route.id ?? route.path,
          title: route.title,
        });
      },
    },
    assets: {
      list: () => [],
      has: () => false,
      getBlob: unavailableAsset,
      getUrl: unavailableAsset,
    },
    onDisable: (cb) => {
      const callbacks = disableCallbacks.get(addonId) ?? new Set<() => void>();
      callbacks.add(cb);
      disableCallbacks.set(addonId, callbacks);
    },
    api: createAddonHostAPI(addonId, permissions),
  };
}
