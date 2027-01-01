/**
 * Type utilities for bridging between main app and addon SDK types
 * These utilities help convert between the main app's internal types and the SDK's public types
 */

import type { EventCallback, UnlistenFn } from "@/adapters";
import type {
  Account,
  AccountValuation,
  Activity,
  ActivityBulkMutationRequest,
  ActivityBulkMutationResult,
  ActivityCreate,
  ActivityDetails,
  ActivityImport,
  ActivityUpdate,
  Asset,
  CheckHoldingsImportResult,
  ContributionLimit,
  DepositsCalculation,
  ExchangeRate,
  ExchangeRateDateQuery,
  ExchangeRateDateResult,
  Goal,
  GoalFundingRule,
  GoalFundingRuleInput,
  Holding,
  HoldingsSnapshotInput,
  ImportActivitiesResult,
  ImportHoldingsCsvResult,
  ImportMappingData,
  InternalTransferPairRequest,
  InternalTransferPairResponse,
  MarketDataProviderInfo,
  NewContributionLimit,
  Quote,
  SnapshotInfo,
  SymbolSearchResult,
  Settings,
  SimplePerformanceResult,
  TransferMatchCandidate,
  TransferMatchCandidateRequest,
  UpdateAssetProfile,
} from "@/lib/types";
import type { HoldingInput } from "@/adapters";
import type {
  AccountScope,
  AllocationTarget,
  AllocationTargetWeight,
  AlternativeAssetHolding,
  DriftReport,
  TaxonomyCategory,
  TaxonomyWithCategories,
} from "@/lib/types";
import type {
  CashActivitySearchRequest,
  CashActivitySearchResponse,
} from "@/features/spending/types/cash-activity";
import type {
  BudgetSnapshot,
  BudgetTarget,
  BudgetTargetInput,
  NewBudgetTarget,
} from "@/features/spending/types/budget";
import type { SpendingEvent, EventType } from "@/features/spending/types/event";
import type { SpendingContext } from "@/features/spending/adapters/settings";
import type { MonthlyReport, ReportRequest } from "@/features/spending/types/report";
import type {
  CategorizationRule as InternalCategorizationRule,
  NewCategorizationRule,
} from "@/features/spending/types/rule";
import {
  SPEND_CATEGORY_KIND_TO_TAXONOMY_ID,
  TAXONOMY_ID_TO_SPEND_CATEGORY_KIND,
} from "../adapters/shared/spending";
import type {
  ActivityUpdate as SDKActivityUpdate,
  ActivityType,
  AllocationDrift as SDKAllocationDrift,
  AllocationTarget as SDKAllocationTarget,
  BudgetTarget as SDKBudgetTarget,
  BudgetTargetInput as SDKBudgetTargetInput,
  CategorizationRule as SDKCategorizationRule,
  CategorizationRuleInput,
  Goal as SDKGoal,
  GoalAllocation as SDKGoalAllocation,
  HostAPI as SDKHostAPI,
  NetworkRequest as SDKNetworkRequest,
  NetworkResponse as SDKNetworkResponse,
  Permission,
  RedirectFlowOptions,
  RedirectFlowResult,
  SpendCategory,
  SpendCategoryKind,
} from "@wealthfolio/addon-sdk";
import { isBaselineCategory } from "@wealthfolio/addon-sdk";
import { deriveRuleId } from "./spending-rule-key";

/**
 * Converts an internal rule to the addon-facing shape. Returns null when the
 * rule's taxonomy/category isn't a resolvable spend-category kind — this
 * should never happen for a rule created via `saveRule`, which always sets
 * both, but guards against a caller reading back a rule it didn't create.
 */
function toSDKCategorizationRule(rule: InternalCategorizationRule): SDKCategorizationRule | null {
  const kind = rule.taxonomyId ? TAXONOMY_ID_TO_SPEND_CATEGORY_KIND[rule.taxonomyId] : undefined;
  // The SDK knows rules that match text only.
  if (!kind || !rule.categoryId || rule.matchType === "payee") return null;
  return {
    id: rule.id,
    name: rule.name,
    pattern: rule.pattern,
    matchType: rule.matchType,
    kind,
    categoryId: rule.categoryId,
    activityType: (rule.activityType ?? undefined) as ActivityType | undefined,
    accountId: rule.accountId ?? undefined,
    priority: rule.priority,
    createdAt: rule.createdAt,
    updatedAt: rule.updatedAt,
  };
}

const DEFAULT_BUDGET_PERIOD = "default";

/**
 * An amount in plain decimal notation with exactly the value it names: the
 * digits of an exponent form ("1e-21", or a number's shortest form) are moved,
 * never rounded, so 1e-21 is not "0". Other text, and an exponent too large
 * for any amount the host accepts, is returned as it is for the host to refuse.
 */
function plainDecimal(amount: string): string {
  const match = /^([+-]?)(\d*)(?:\.(\d*))?e([+-]?\d+)$/i.exec(amount.trim());
  if (!match || !`${match[2]}${match[3] ?? ""}` || Math.abs(Number(match[4])) > 100) {
    return amount;
  }
  const [, rawSign, whole, fraction = "", exponent] = match;
  const sign = rawSign === "-" ? "-" : "";
  const digits = whole + fraction;
  const point = whole.length + Number(exponent);
  if (point <= 0) return `${sign}0.${"0".repeat(-point)}${digits}`;
  if (point >= digits.length) return `${sign}${digits}${"0".repeat(point - digits.length)}`;
  return `${sign}${digits.slice(0, point)}.${digits.slice(point)}`;
}

/** The category or group a target is upserted by; a category's taxonomy defaults to spending. */
function budgetTargetSlot(target: {
  targetType: string;
  taxonomyId?: string | null;
  categoryId?: string | null;
  groupId?: string | null;
}): string {
  return target.targetType === "group_buffer"
    ? `group_buffer:${target.groupId ?? ""}`
    : `category:${target.taxonomyId ?? "spending_categories"}:${target.categoryId ?? ""}`;
}

/**
 * SDK amounts may be numbers; the host stores decimal strings. Addons are
 * untyped JavaScript at runtime, so the shape is checked before mapping: a
 * conversion must never turn a malformed input into a valid target.
 */
function toInternalBudgetTargetInput(
  input: SDKBudgetTargetInput | SDKBudgetTarget,
): BudgetTargetInput {
  const raw = input as unknown as Record<string, unknown>;
  const amount = raw?.amount;
  const validAmount =
    typeof amount === "string" || (typeof amount === "number" && Number.isFinite(amount));
  if (!validAmount) {
    throw new Error("Budget target amount must be a number or a decimal string");
  }
  // Amounts are written as plain decimals: String(1e-7) is "1e-7", which the
  // host would store as is and later fail to read back as an amount.
  const amountText = plainDecimal(String(amount));
  // A field of the other target type is refused, not dropped: saving the rest
  // would store a target the addon didn't ask for. Null counts as absent, so
  // targets read back from getTargets can be written again.
  const present = (field: string) => raw[field] !== undefined && raw[field] !== null;
  if (raw.targetType === "group_buffer") {
    if (typeof raw.groupId !== "string") {
      throw new Error("A group_buffer target needs a string groupId");
    }
    if (present("categoryId") || present("taxonomyId")) {
      throw new Error("A group_buffer target can't have a categoryId or taxonomyId");
    }
    return { targetType: "group_buffer", groupId: raw.groupId, amount: amountText };
  }
  if (raw.targetType === "category") {
    if (present("groupId")) {
      throw new Error("A category target can't have a groupId");
    }
    const taxonomyId = raw.taxonomyId ?? null;
    if (
      typeof raw.categoryId !== "string" ||
      !(taxonomyId === null || typeof taxonomyId === "string")
    ) {
      throw new Error("A category target needs a string categoryId and taxonomyId");
    }
    return {
      targetType: "category",
      taxonomyId,
      categoryId: raw.categoryId,
      amount: amountText,
    };
  }
  throw new Error("Budget target type must be 'category' or 'group_buffer'");
}

/**
 * Converts an internal allocation target and its weights to the addon-facing
 * shape. `categories` is keyed by `${taxonomyId}:${categoryId}` (category ids
 * are only unique within a taxonomy); only the categories the target weights
 * reach the addon.
 */
function toSDKAllocationTarget(
  target: AllocationTarget,
  weights: AllocationTargetWeight[],
  categories: Map<string, TaxonomyCategory>,
): SDKAllocationTarget {
  return {
    id: target.id,
    name: target.name,
    scopeType: target.scopeType,
    scopeId: target.scopeId ?? null,
    taxonomyId: target.taxonomyId,
    driftBandBps: target.driftBandBps,
    bandType: target.bandType,
    relativeFactorBps: target.relativeFactorBps,
    allowSells: target.allowSells,
    wholeSharesOnly: target.wholeSharesOnly,
    minTradeAmount: target.minTradeAmount,
    maxTurnoverBps: target.maxTurnoverBps ?? null,
    weights: weights.map((weight) => {
      const category = categories.get(`${weight.taxonomyId}:${weight.categoryId}`);
      return {
        categoryId: weight.categoryId,
        categoryKey: category?.key ?? weight.categoryId,
        categoryName: category?.name ?? weight.categoryId,
        targetBps: weight.targetBps,
      };
    }),
    createdAt: target.createdAt,
    updatedAt: target.updatedAt,
  };
}

function toSDKAllocationDrift(report: DriftReport): SDKAllocationDrift {
  return {
    targetId: report.targetId,
    scopeType: report.scopeType,
    scopeId: report.scopeId ?? null,
    baseCurrency: report.baseCurrency,
    totalValue: report.totalValue,
    maxDriftBps: report.maxDriftBps,
    outOfBandCount: report.outOfBandCount,
    deployableCash: report.deployableCash,
    rows: report.rows.map((row) => ({
      categoryId: row.categoryId,
      categoryName: row.categoryName,
      currentBps: row.currentBps,
      targetBps: row.targetBps,
      driftBps: row.driftBps,
      currentValue: row.currentValue,
      targetValue: row.targetValue,
      valueDelta: row.valueDelta,
      effectiveBandBps: row.effectiveBandBps,
      status: row.status,
      isCash: row.isCash,
    })),
  };
}

/**
 * Internal HostAPI interface that matches the actual command function signatures
 * This allows us to maintain type safety internally while providing a clean SDK interface
 */
export interface InternalHostAPI {
  // Core data access
  getHoldings: SDKHostAPI["portfolio"]["getHoldings"];
  getActivities(accountId?: string): Promise<ActivityDetails[]>;
  getAccounts(includeArchived?: boolean): Promise<Account[]>;
  getAlternativeHoldings(): Promise<AlternativeAssetHolding[]>;

  // Allocation targets (read-only)
  listAllocationTargets(): Promise<AllocationTarget[]>;
  listAllocationTargetWeights(targetId: string): Promise<AllocationTargetWeight[]>;
  getAllocationTargetDrift(
    targetId: string,
    filter: AccountScope,
    options?: { includeHoldings?: boolean },
  ): Promise<DriftReport>;
  getTaxonomy(id: string): Promise<TaxonomyWithCategories | null>;

  // Exchange rates
  getExchangeRates(): Promise<ExchangeRate[]>;
  updateExchangeRate(updatedRate: ExchangeRate): Promise<ExchangeRate>;
  addExchangeRate(newRate: Omit<ExchangeRate, "id">): Promise<ExchangeRate>;
  getExchangeRatesForDates(pairs: ExchangeRateDateQuery[]): Promise<ExchangeRateDateResult[]>;

  // Spend categorization
  isSpendingEnabled(): Promise<boolean>;
  getSpendingContext(): Promise<SpendingContext>;
  getBudgetReadonly(periodKey?: string): Promise<BudgetSnapshot>;
  upsertBudgetTarget(target: NewBudgetTarget, periodKey?: string): Promise<BudgetSnapshot>;
  listSpendingEvents(): Promise<SpendingEvent[]>;
  listSpendingEventTypes(): Promise<EventType[]>;
  assignSpendingCategory(
    activityId: string,
    taxonomyId: string,
    categoryId: string,
  ): Promise<unknown>;
  unassignSpendingCategory(activityId: string, taxonomyId: string): Promise<void>;
  setSpendingEvent(activityId: string, eventId: string | null): Promise<unknown>;

  searchCashActivities(request: CashActivitySearchRequest): Promise<CashActivitySearchResponse>;
  getSpendingReport(request: ReportRequest): Promise<MonthlyReport>;
  getSpendCategories(kind?: SpendCategoryKind): Promise<SpendCategory[]>;
  listCategorizationRules(): Promise<InternalCategorizationRule[]>;
  upsertCategorizationRule(rule: NewCategorizationRule): Promise<InternalCategorizationRule>;
  deleteCategorizationRuleById(id: string): Promise<void>;
  rerunCategorizationRulesForAddon(onlyUncategorized?: boolean): Promise<number>;

  // Budgets
  setBudgetTargets(periodKey: string, targets: BudgetTargetInput[]): Promise<BudgetTarget[]>;
  deleteBudgetTargets(periodKey: string, ids: string[]): Promise<void>;

  // Contribution limits
  getContributionLimit(): Promise<ContributionLimit[]>;
  createContributionLimit(newLimit: NewContributionLimit): Promise<ContributionLimit>;
  updateContributionLimit(
    id: string,
    updatedLimit: NewContributionLimit,
  ): Promise<ContributionLimit>;
  calculateDepositsForLimit(limitId: string): Promise<DepositsCalculation>;

  // Goals
  getGoals(): Promise<Goal[]>;
  createGoal(goal: unknown): Promise<Goal>;
  updateGoal(goal: unknown): Promise<Goal>;
  getGoalFunding(goalId: string): Promise<GoalFundingRule[]>;
  saveGoalFunding(goalId: string, rules: GoalFundingRuleInput[]): Promise<GoalFundingRule[]>;

  // Market data
  searchTicker(query: string): Promise<SymbolSearchResult[]>;
  fetchDividends(
    symbol: string,
    options?: {
      exchangeMic?: string;
      instrumentType?: string;
      quoteCcy?: string;
      providerId?: string;
      startDate?: string;
      endDate?: string;
    },
  ): Promise<{ amount: number; date: number; currency?: string }[]>;
  syncHistoryQuotes(): Promise<void>;
  getAssetProfile(assetId: string): Promise<Asset>;
  updateAssetProfile(payload: UpdateAssetProfile): Promise<Asset>;
  updateQuoteMode(assetId: string, quoteMode: string): Promise<Asset>;
  updateQuote(symbol: string, quote: Quote): Promise<void>;
  syncMarketData(
    assetIds: string[],
    refetchAll: boolean,
    refetchRecentDays?: number,
  ): Promise<void>;
  getQuoteHistory(symbol: string): Promise<Quote[]>;
  getMarketDataProviders(): Promise<MarketDataProviderInfo[]>;

  // Portfolio
  updatePortfolio(): Promise<void>;
  recalculatePortfolio(): Promise<void>;
  getIncomeSummary: SDKHostAPI["portfolio"]["getIncomeSummary"];
  getHistoricalValuations: SDKHostAPI["portfolio"]["getHistoricalValuations"];
  getLatestValuations(accountIds: string[]): Promise<AccountValuation[]>;
  calculatePerformanceHistory: SDKHostAPI["performance"]["calculateHistory"];
  calculatePerformanceSummary: SDKHostAPI["performance"]["calculateSummary"];
  calculateAccountsSimplePerformance(accountIds: string[]): Promise<SimplePerformanceResult[]>;
  getHolding(accountId: string, assetId: string): Promise<Holding | null>;

  // Settings
  getSettings(): Promise<Settings>;
  updateSettings(settingsUpdate: Partial<Settings>): Promise<Settings>;
  backupDatabase(): Promise<{ filename: string }>;

  // Account management
  createAccount(account: unknown): Promise<Account>;
  updateAccount(account: unknown): Promise<Account>;

  // Activity management
  searchActivities: SDKHostAPI["activities"]["search"];
  createActivity(activity: ActivityCreate): Promise<Activity>;
  updateActivity(activity: ActivityUpdate): Promise<Activity>;
  saveActivities(request: ActivityBulkMutationRequest): Promise<ActivityBulkMutationResult>;

  // File operations
  openCsvFileDialog(): Promise<null | string | string[]>;
  openFileSaveDialog(fileContent: Uint8Array | Blob | string, fileName: string): Promise<unknown>;

  // Event listeners - Import
  listenImportFileDropHover<T>(handler: EventCallback<T>): Promise<UnlistenFn>;
  listenImportFileDrop<T>(handler: EventCallback<T>): Promise<UnlistenFn>;
  listenImportFileDropCancelled<T>(handler: EventCallback<T>): Promise<UnlistenFn>;

  // Event listeners - Portfolio
  listenPortfolioUpdateStart<T>(handler: EventCallback<T>): Promise<UnlistenFn>;
  listenPortfolioUpdateComplete<T>(handler: EventCallback<T>): Promise<UnlistenFn>;
  listenPortfolioUpdateError<T>(handler: EventCallback<T>): Promise<UnlistenFn>;
  listenMarketSyncStart<T>(handler: EventCallback<T>): Promise<UnlistenFn>;
  listenMarketSyncComplete<T>(handler: EventCallback<T>): Promise<UnlistenFn>;

  // Activity import
  importActivities(params: { activities: ActivityImport[] }): Promise<ImportActivitiesResult>;
  checkActivitiesImport(params: { activities: ActivityImport[] }): Promise<ActivityImport[]>;
  getAccountImportMapping(accountId: string, contextKind?: string): Promise<ImportMappingData>;
  saveAccountImportMapping(mapping: ImportMappingData): Promise<ImportMappingData>;

  // Transfer pairing
  getTransferPairForActivity(activityId: string): Promise<InternalTransferPairResponse | null>;
  findTransferMatchCandidates(
    request: TransferMatchCandidateRequest,
  ): Promise<TransferMatchCandidate[]>;
  saveInternalTransferPair(
    request: InternalTransferPairRequest,
  ): Promise<InternalTransferPairResponse>;
  linkTransferActivities(activityAId: string, activityBId: string): Promise<[Activity, Activity]>;
  unlinkTransferActivities(activityAId: string, activityBId: string): Promise<[Activity, Activity]>;

  // Snapshots
  getSnapshots(accountId: string, dateFrom?: string, dateTo?: string): Promise<SnapshotInfo[]>;
  getSnapshotByDate(accountId: string, date: string): Promise<Holding[]>;
  saveManualHoldings(
    accountId: string,
    holdings: HoldingInput[],
    cashBalances: Record<string, string>,
    snapshotDate?: string,
  ): Promise<void>;
  checkHoldingsImport(
    accountId: string,
    snapshots: HoldingsSnapshotInput[],
  ): Promise<CheckHoldingsImportResult>;
  importHoldingsCsv(
    accountId: string,
    snapshots: HoldingsSnapshotInput[],
  ): Promise<ImportHoldingsCsvResult>;
  deleteSnapshot(accountId: string, date: string, snapshotId?: string): Promise<void>;

  // Logger functions (internal - these are the raw logger functions)
  logError(message: string): void;
  logInfo(message: string): void;
  logWarn(message: string): void;
  logTrace(message: string): void;
  logDebug(message: string): void;

  // Navigation functions
  navigateToRoute(route: string): Promise<void>;
  openExternalUrl(url: string): Promise<void>;
  getAddonRedirectUri(): Promise<string>;
  startAddonRedirectFlow(options: RedirectFlowOptions): Promise<RedirectFlowResult>;

  // Query functions
  getQueryClient(): unknown;
  invalidateQueries(queryKey: string | string[]): void;
  refetchQueries(queryKey: string | string[]): void;

  // Network functions
  addonNetworkRequest(request: SDKNetworkRequest): Promise<SDKNetworkResponse>;
  getAddonApprovedHosts(): Promise<string[]>;

  // Toast functions
  toastSuccess(message: string): void;
  toastError(message: string): void;
  toastWarning(message: string): void;
  toastInfo(message: string): void;
}

// `secrets` and `storage` are attached separately in createAddonHostAPI (both
// are addon-scoped and wired directly to adapters, not through this bridge).
type SDKApiWithoutSecrets = Omit<SDKHostAPI, "secrets" | "storage">;
type PermissionFunctionInput = Permission["functions"][number] | string;

export interface PermissionGuard {
  canUse(category: string, functionName: string): boolean;
  assertCanUse(category: string, functionName: string): void;
}

export function createPermissionGuard(
  addonId: string,
  permissions: Permission[] | undefined,
): PermissionGuard {
  const allowed = new Set<string>();

  for (const permission of permissions ?? []) {
    for (const fn of (permission.functions ?? []) as PermissionFunctionInput[]) {
      if (typeof fn === "string") {
        allowed.add(`${permission.category}:${fn}`);
      } else if (typeof fn.name === "string" && fn.isDeclared !== false) {
        allowed.add(`${permission.category}:${fn.name}`);
      }
    }
  }

  const isAllowed = (category: string, functionName: string) =>
    isBaselineCategory(category) || allowed.has(`${category}:${functionName}`);

  return {
    canUse: isAllowed,
    assertCanUse: (category: string, functionName: string) => {
      if (!isAllowed(category, functionName)) {
        const error = new Error(
          `Addon '${addonId}' is not allowed to call ${category}.${functionName}`,
        );
        // Lets callers surface permission denials distinctly from other errors.
        error.name = "AddonPermissionDenied";
        throw error;
      }
    },
  };
}

// Native update controls are not addon capabilities. Keep this projection
// explicit when the native DTO grows; `notes` is a legacy alias for `comment`.
const ADDON_ACTIVITY_UPDATE_FIELDS = new Set<string>([
  "id",
  "accountId",
  "activityType",
  "subtype",
  "activityDate",
  "sourceGroupId",
  "asset",
  "symbol",
  "quantity",
  "unitPrice",
  "amount",
  "currency",
  "fee",
  "tax",
  "status",
  "needsReview",
  "comment",
  "description",
  "notes",
  "fxRate",
  "metadata",
] satisfies (keyof SDKActivityUpdate | "notes")[]);

function addonActivityUpdate(input: ActivityUpdate): ActivityUpdate {
  return Object.fromEntries(
    Object.entries(input).filter(([key]) => ADDON_ACTIVITY_UPDATE_FIELDS.has(key)),
  ) as unknown as ActivityUpdate;
}

// An addon's import rows reach the host with their source record ID behind
// `addon:<id>:` and their metadata under `addons[<id>]`. ID matching is scoped
// to the addon, and its metadata can't set the keys Wealthfolio reads.
// Returned rows remove the host namespace; IDs are trimmed and blanks omitted.
function addonImportRows(addonId: string) {
  const prefix = `addon:${addonId}:`;
  const toHost = ({ sourceRecordId, metadata, ...row }: ActivityImport): ActivityImport => {
    const id = sourceRecordId?.trim();
    return {
      ...row,
      ...(id ? { sourceRecordId: `${prefix}${id}` } : {}),
      ...(metadata == null ? {} : { metadata: { addons: { [addonId]: metadata } } }),
    };
  };
  const fromHost = ({ sourceRecordId, metadata, ...row }: ActivityImport): ActivityImport => {
    const addons = metadata?.addons as Record<string, unknown> | undefined;
    const own = addons?.[addonId] as Record<string, unknown> | undefined;
    return {
      ...row,
      ...(sourceRecordId?.startsWith(prefix)
        ? { sourceRecordId: sourceRecordId.slice(prefix.length) }
        : {}),
      ...(own == null ? {} : { metadata: own }),
    };
  };
  return { toHost, fromHost };
}

function guardNamespace<T extends Record<string, unknown>>(
  namespace: T,
  category: string,
  guard?: PermissionGuard,
): T {
  if (!guard) {
    return namespace;
  }

  return Object.fromEntries(
    Object.entries(namespace).map(([functionName, value]) => [
      functionName,
      typeof value === "function"
        ? (...args: unknown[]) => {
            guard.assertCanUse(category, functionName);
            return (value as (...innerArgs: unknown[]) => unknown)(...args);
          }
        : value,
    ]),
  ) as T;
}

function guardEventsNamespace<T extends SDKApiWithoutSecrets["events"]>(
  namespace: T,
  guard?: PermissionGuard,
): T {
  if (!guard) {
    return namespace;
  }

  return Object.fromEntries(
    Object.entries(namespace).map(([eventGroup, handlers]) => [
      eventGroup,
      guardNamespace(handlers as Record<string, unknown>, "events", guard),
    ]),
  ) as unknown as T;
}

/**
 * Type bridge utility to convert between internal and SDK types
 * This handles the mapping between the actual implementation types and the public SDK types
 */
export function createSDKHostAPIBridge(
  internalAPI: InternalHostAPI,
  addonId?: string,
  guard?: PermissionGuard,
): SDKApiWithoutSecrets {
  // Create logger with addon prefix
  const createAddonLogger = (prefix: string) => ({
    error: (message: string) => internalAPI.logError(`[${prefix}] ${message}`),
    info: (message: string) => internalAPI.logInfo(`[${prefix}] ${message}`),
    warn: (message: string) => internalAPI.logWarn(`[${prefix}] ${message}`),
    trace: (message: string) => internalAPI.logTrace(`[${prefix}] ${message}`),
    debug: (message: string) => internalAPI.logDebug(`[${prefix}] ${message}`),
  });
  const importRows = addonImportRows(addonId || "unknown-addon");

  // Account ids and group names need the accounts permission, so the settings one
  // leaves the orders out.
  const withoutAccountOrder = <T extends Partial<Settings>>({
    accountOrder: _accountOrder,
    accountGroupOrder: _accountGroupOrder,
    ...settings
  }: T) => settings;

  const toSDKGoal = (goal: Goal): SDKGoal => {
    const targetAmount = goal.targetAmount ?? goal.summaryTargetAmount ?? 0;

    return {
      id: goal.id,
      goalType: goal.goalType,
      title: goal.title,
      description: goal.description ?? undefined,
      targetAmount,
      statusLifecycle: goal.statusLifecycle,
      statusHealth: goal.statusHealth,
      priority: goal.priority,
      coverImageKey: goal.coverImageKey ?? undefined,
      currency: goal.currency ?? undefined,
      startDate: goal.startDate ?? undefined,
      targetDate: goal.targetDate ?? undefined,
      summaryCurrentValue: goal.summaryCurrentValue ?? undefined,
      summaryProgress: goal.summaryProgress ?? undefined,
      projectedCompletionDate: goal.projectedCompletionDate ?? undefined,
      projectedValueAtTargetDate: goal.projectedValueAtTargetDate ?? undefined,
      summaryTargetAmount: goal.summaryTargetAmount ?? targetAmount,
      createdAt: goal.createdAt ?? undefined,
      updatedAt: goal.updatedAt ?? undefined,
    };
  };

  const toSDKGoalAllocation = (rule: GoalFundingRule): SDKGoalAllocation => ({
    id: rule.id,
    goalId: rule.goalId,
    accountId: rule.accountId,
    sharePercent: rule.sharePercent,
    taxBucket: rule.taxBucket,
  });

  const toGoalFundingRuleInput = (allocation: SDKGoalAllocation): GoalFundingRuleInput => {
    if (!Number.isFinite(allocation.sharePercent)) {
      throw new Error("Goal allocation sharePercent must be a number");
    }
    return {
      accountId: allocation.accountId,
      sharePercent: allocation.sharePercent,
      taxBucket: allocation.taxBucket,
    };
  };

  const getGoalAllocations = async (): Promise<SDKGoalAllocation[]> => {
    const goals = await internalAPI.getGoals();
    const allocations = await Promise.all(goals.map((goal) => internalAPI.getGoalFunding(goal.id)));
    return allocations.flat().map(toSDKGoalAllocation);
  };

  const getGoalFunding = async (goalId: string): Promise<SDKGoalAllocation[]> => {
    const rules = await internalAPI.getGoalFunding(goalId);
    return rules.map(toSDKGoalAllocation);
  };

  const saveGoalFunding = async (
    goalId: string,
    allocations: SDKGoalAllocation[],
  ): Promise<SDKGoalAllocation[]> => {
    const rules = await internalAPI.saveGoalFunding(
      goalId,
      allocations.map(toGoalFundingRuleInput),
    );
    return rules.map(toSDKGoalAllocation);
  };

  const updateGoalAllocations = async (allocations: SDKGoalAllocation[]): Promise<void> => {
    const byGoalId = new Map<string, GoalFundingRuleInput[]>();
    for (const allocation of allocations) {
      const rules = byGoalId.get(allocation.goalId) ?? [];
      rules.push(toGoalFundingRuleInput(allocation));
      byGoalId.set(allocation.goalId, rules);
    }

    await Promise.all(
      Array.from(byGoalId, ([goalId, rules]) => internalAPI.saveGoalFunding(goalId, rules)),
    );
  };

  const accounts = guardNamespace(
    {
      getAll: (includeArchived?: boolean) => internalAPI.getAccounts(includeArchived),
      create: internalAPI.createAccount,
    },
    "accounts",
    guard,
  );
  const portfolio = guardNamespace(
    {
      getHoldings: internalAPI.getHoldings,
      getHolding: internalAPI.getHolding,
      update: internalAPI.updatePortfolio,
      recalculate: internalAPI.recalculatePortfolio,
      getIncomeSummary: internalAPI.getIncomeSummary,
      getHistoricalValuations: internalAPI.getHistoricalValuations,
      getLatestValuations: internalAPI.getLatestValuations,
    },
    "portfolio",
    guard,
  );
  const activities = guardNamespace(
    {
      getAll: internalAPI.getActivities,
      search: internalAPI.searchActivities,
      create: internalAPI.createActivity,
      update: (input: ActivityUpdate) => internalAPI.updateActivity(addonActivityUpdate(input)),
      saveMany: (input: ActivityUpdate[] | ActivityBulkMutationRequest) => {
        const request = Array.isArray(input) ? { updates: input } : input;
        return internalAPI.saveActivities({
          ...(request.creates === undefined ? {} : { creates: request.creates }),
          ...(request.updates === undefined
            ? {}
            : { updates: request.updates.map(addonActivityUpdate) }),
          ...(request.deleteIds === undefined ? {} : { deleteIds: request.deleteIds }),
        });
      },
      import: async (activities: ActivityImport[]) => {
        const result = await internalAPI.importActivities({
          activities: activities.map(importRows.toHost),
        });
        return { ...result, activities: result.activities.map(importRows.fromHost) };
      },
      checkImport: async (activities: ActivityImport[]) =>
        (
          await internalAPI.checkActivitiesImport({
            activities: activities.map(importRows.toHost),
          })
        ).map(importRows.fromHost),
      getImportMapping: internalAPI.getAccountImportMapping,
      saveImportMapping: internalAPI.saveAccountImportMapping,
      getTransferPair: internalAPI.getTransferPairForActivity,
      findTransferMatchCandidates: internalAPI.findTransferMatchCandidates,
      saveTransferPair: internalAPI.saveInternalTransferPair,
      linkTransfer: internalAPI.linkTransferActivities,
      unlinkTransfer: internalAPI.unlinkTransferActivities,
    },
    "activities",
    guard,
  );
  const market = guardNamespace(
    {
      searchTicker: internalAPI.searchTicker,
      syncHistory: internalAPI.syncHistoryQuotes,
      sync: internalAPI.syncMarketData,
      getProviders: internalAPI.getMarketDataProviders,
      fetchDividends: internalAPI.fetchDividends,
    },
    "market-data",
    guard,
  );
  const assets = guardNamespace(
    {
      getProfile: internalAPI.getAssetProfile,
      updateProfile: internalAPI.updateAssetProfile,
      updateQuoteMode: internalAPI.updateQuoteMode,
    },
    "assets",
    guard,
  );
  const alternativeAssets = guardNamespace(
    {
      getAll: internalAPI.getAlternativeHoldings,
    },
    "alternative-assets",
    guard,
  );
  const listLiveAllocationTargets = async (): Promise<AllocationTarget[]> =>
    (await internalAPI.listAllocationTargets()).filter((target) => !target.archivedAt);
  const allocationTargets = guardNamespace(
    {
      getAll: async (): Promise<SDKAllocationTarget[]> => {
        const targets = await listLiveAllocationTargets();
        const taxonomyIds = [...new Set(targets.map((target) => target.taxonomyId))];
        const taxonomies = await Promise.all(taxonomyIds.map((id) => internalAPI.getTaxonomy(id)));
        const categories = new Map<string, TaxonomyCategory>();
        for (const taxonomy of taxonomies) {
          for (const category of taxonomy?.categories ?? []) {
            categories.set(`${category.taxonomyId}:${category.id}`, category);
          }
        }
        return Promise.all(
          targets.map(async (target) =>
            toSDKAllocationTarget(
              target,
              await internalAPI.listAllocationTargetWeights(target.id),
              categories,
            ),
          ),
        );
      },
      getDrift: async (targetId: string): Promise<SDKAllocationDrift | null> => {
        const targets = await listLiveAllocationTargets();
        if (!targets.some((target) => target.id === targetId)) return null;
        // Drift always covers the target's own scope; the web runtime still
        // requires a well-formed filter, which it then ignores.
        const report = await internalAPI.getAllocationTargetDrift(
          targetId,
          { type: "all" },
          { includeHoldings: false },
        );
        return toSDKAllocationDrift(report);
      },
    },
    "allocation-targets",
    guard,
  );
  const quotes = guardNamespace(
    {
      update: internalAPI.updateQuote,
      getHistory: internalAPI.getQuoteHistory,
    },
    "quotes",
    guard,
  );
  const performance = guardNamespace(
    {
      calculateHistory: internalAPI.calculatePerformanceHistory,
      calculateSummary: internalAPI.calculatePerformanceSummary,
      calculateAccountsSimple: internalAPI.calculateAccountsSimplePerformance,
    },
    "performance",
    guard,
  );
  const exchangeRates = guardNamespace(
    {
      getAll: internalAPI.getExchangeRates,
      update: internalAPI.updateExchangeRate,
      add: internalAPI.addExchangeRate,
      getRatesForDates: internalAPI.getExchangeRatesForDates,
    },
    "currency",
    guard,
  );
  const spendingCategorization = guardNamespace(
    {
      isEnabled: internalAPI.isSpendingEnabled,
      getContext: internalAPI.getSpendingContext,
      getBudget: internalAPI.getBudgetReadonly,
      getEvents: internalAPI.listSpendingEvents,
      getEventTypes: internalAPI.listSpendingEventTypes,
      getReport: internalAPI.getSpendingReport,
      getCategories: internalAPI.getSpendCategories,
      getRules: async (): Promise<SDKCategorizationRule[]> => {
        const prefix = `addon:${addonId || "unknown-addon"}:`;
        const rules = await internalAPI.listCategorizationRules();
        const own: SDKCategorizationRule[] = [];
        for (const rule of rules) {
          if (!rule.id.startsWith(prefix)) continue;
          const sdkRule = toSDKCategorizationRule(rule);
          if (sdkRule) own.push(sdkRule);
        }
        return own;
      },
      saveRule: async (input: CategorizationRuleInput): Promise<SDKCategorizationRule> => {
        const id = await deriveRuleId(addonId || "unknown-addon", input.ruleKey);
        const taxonomyId = SPEND_CATEGORY_KIND_TO_TAXONOMY_ID[input.kind];
        if (typeof taxonomyId !== "string") {
          throw new Error(`Unsupported spend category kind '${String(input.kind)}'`);
        }
        const saved = await internalAPI.upsertCategorizationRule({
          id,
          name: input.name,
          pattern: input.pattern,
          matchType: input.matchType ?? "contains",
          taxonomyId,
          categoryId: input.categoryId,
          activityType: input.activityType ?? null,
          isGlobal: !input.accountId,
          accountId: input.accountId ?? null,
          priority: input.priority ?? 0,
        });
        const sdkRule = toSDKCategorizationRule(saved);
        if (!sdkRule) {
          throw new Error(`Saved rule '${saved.id}' is missing a resolvable category`);
        }
        return sdkRule;
      },
      deleteRule: async (ruleKey: string): Promise<void> => {
        const id = await deriveRuleId(addonId || "unknown-addon", ruleKey);
        await internalAPI.deleteCategorizationRuleById(id);
      },
      rerunRules: (onlyUncategorized?: boolean): Promise<number> =>
        internalAPI.rerunCategorizationRulesForAddon(onlyUncategorized ?? true),
    },
    "spending",
    guard,
  );
  const spendingActivities = guardNamespace(
    {
      searchCashActivities: internalAPI.searchCashActivities,
      assignCategory: async (
        activityId: string,
        kind: keyof typeof SPEND_CATEGORY_KIND_TO_TAXONOMY_ID,
        categoryId: string,
      ): Promise<void> => {
        const taxonomy = SPEND_CATEGORY_KIND_TO_TAXONOMY_ID[kind];
        if (!taxonomy) throw new Error("Unsupported Spending category kind");
        await internalAPI.assignSpendingCategory(activityId, taxonomy, categoryId);
      },
      unassignCategory: async (
        activityId: string,
        kind: keyof typeof SPEND_CATEGORY_KIND_TO_TAXONOMY_ID,
      ): Promise<void> => {
        const taxonomy = SPEND_CATEGORY_KIND_TO_TAXONOMY_ID[kind];
        if (!taxonomy) throw new Error("Unsupported Spending category kind");
        await internalAPI.unassignSpendingCategory(activityId, taxonomy);
      },
      setEvent: async (activityId: string, eventId: string | null): Promise<void> => {
        if (eventId === undefined)
          throw new Error("eventId is required; pass null explicitly to untag");
        await internalAPI.setSpendingEvent(activityId, eventId);
      },
    },
    "activities",
    guard,
  );
  const spendingBudgets = guardNamespace(
    { upsertBudgetTarget: internalAPI.upsertBudgetTarget },
    "budgets",
    guard,
  );
  const spending = { ...spendingCategorization, ...spendingActivities, ...spendingBudgets };
  // Groups and targets come from the read-only "default" snapshot: it computes
  // no actuals, never seeds groups, and holds every period's targets, so
  // getTargets filters by period.
  const budgets = guardNamespace(
    {
      getGroups: async () =>
        (await internalAPI.getBudgetReadonly(DEFAULT_BUDGET_PERIOD)).state.groups,
      getTargets: async (periodKey: string) =>
        (await internalAPI.getBudgetReadonly(DEFAULT_BUDGET_PERIOD)).state.targets.filter(
          (target) => target.periodKey === periodKey,
        ),
      // Async so a malformed input rejects the call before anything is sent.
      setTargets: async (
        periodKey: string,
        targets: (SDKBudgetTargetInput | SDKBudgetTarget)[],
      ) => {
        const inputs = targets.map(toInternalBudgetTargetInput);
        const stored = await internalAPI.setBudgetTargets(periodKey, inputs);
        // The rest of the period is what getTargets shows: an add-on granted
        // only the write gets back the targets it wrote.
        if (!guard || guard.canUse("budgets", "getTargets")) return stored;
        const written = new Set(inputs.map(budgetTargetSlot));
        return stored.filter((target) => written.has(budgetTargetSlot(target)));
      },
      deleteTargets: (periodKey: string, ids: string[]) =>
        internalAPI.deleteBudgetTargets(periodKey, ids),
    },
    "budgets",
    guard,
  );
  const contributionLimits = guardNamespace(
    {
      getAll: internalAPI.getContributionLimit,
      create: internalAPI.createContributionLimit,
      update: internalAPI.updateContributionLimit,
      calculateDeposits: internalAPI.calculateDepositsForLimit,
    },
    "contribution-limits",
    guard,
  );
  const goals = guardNamespace(
    {
      getAll: async () => (await internalAPI.getGoals()).map(toSDKGoal),
      create: async (goal: unknown) => toSDKGoal(await internalAPI.createGoal(goal)),
      update: async (goal: SDKGoal) => toSDKGoal(await internalAPI.updateGoal(goal)),
      getFunding: getGoalFunding,
      saveFunding: saveGoalFunding,
      getAllocations: getGoalAllocations,
      updateAllocations: updateGoalAllocations,
    },
    "financial-planning",
    guard,
  );
  const settings = guardNamespace(
    {
      get: async () => withoutAccountOrder(await internalAPI.getSettings()),
      update: async (update: Partial<Settings>) =>
        withoutAccountOrder(await internalAPI.updateSettings(withoutAccountOrder(update))),
      backupDatabase: internalAPI.backupDatabase,
    },
    "settings",
    guard,
  );
  const files = guardNamespace(
    {
      openCsvDialog: internalAPI.openCsvFileDialog,
      openSaveDialog: internalAPI.openFileSaveDialog,
    },
    "files",
    guard,
  );
  const snapshots = guardNamespace(
    {
      getAll: internalAPI.getSnapshots,
      getByDate: internalAPI.getSnapshotByDate,
      save: internalAPI.saveManualHoldings,
      checkImport: internalAPI.checkHoldingsImport,
      importSnapshots: internalAPI.importHoldingsCsv,
      delete: internalAPI.deleteSnapshot,
    },
    "snapshots",
    guard,
  );

  const events = guardEventsNamespace(
    {
      import: {
        onDropHover: internalAPI.listenImportFileDropHover,
        onDrop: internalAPI.listenImportFileDrop,
        onDropCancelled: internalAPI.listenImportFileDropCancelled,
      },
      portfolio: {
        onUpdateStart: internalAPI.listenPortfolioUpdateStart,
        onUpdateComplete: internalAPI.listenPortfolioUpdateComplete,
        onUpdateError: internalAPI.listenPortfolioUpdateError,
      },
      market: {
        onSyncStart: internalAPI.listenMarketSyncStart,
        onSyncComplete: internalAPI.listenMarketSyncComplete,
      },
    },
    guard,
  );
  const requestNetwork = (request: SDKNetworkRequest) => {
    guard?.assertCanUse("network", "request");
    if (request.auth) {
      guard?.assertCanUse("secrets", "use");
    }
    return internalAPI.addonNetworkRequest(request);
  };

  return {
    accounts: accounts as unknown as SDKApiWithoutSecrets["accounts"],
    portfolio: portfolio as unknown as SDKApiWithoutSecrets["portfolio"],
    activities: activities as unknown as SDKApiWithoutSecrets["activities"],
    market: market as unknown as SDKApiWithoutSecrets["market"],
    assets: assets as unknown as SDKApiWithoutSecrets["assets"],
    alternativeAssets: alternativeAssets as unknown as SDKApiWithoutSecrets["alternativeAssets"],
    allocationTargets: allocationTargets as unknown as SDKApiWithoutSecrets["allocationTargets"],
    quotes: quotes as unknown as SDKApiWithoutSecrets["quotes"],
    performance: performance as unknown as SDKApiWithoutSecrets["performance"],
    exchangeRates: exchangeRates as unknown as SDKApiWithoutSecrets["exchangeRates"],
    spending: spending as unknown as SDKApiWithoutSecrets["spending"],
    budgets: budgets as unknown as SDKApiWithoutSecrets["budgets"],
    contributionLimits: contributionLimits as unknown as SDKApiWithoutSecrets["contributionLimits"],
    goals: goals as unknown as SDKApiWithoutSecrets["goals"],
    settings: settings as unknown as SDKApiWithoutSecrets["settings"],
    files: files as unknown as SDKApiWithoutSecrets["files"],
    snapshots: snapshots as unknown as SDKApiWithoutSecrets["snapshots"],

    logger: createAddonLogger(addonId || "unknown-addon"),

    events: events as unknown as SDKApiWithoutSecrets["events"],

    navigation: {
      navigate: async (route: string) => {
        return internalAPI.navigateToRoute(route);
      },
      openExternal: async (url: string) => {
        guard?.assertCanUse("external-links", "openExternal");
        return internalAPI.openExternalUrl(url);
      },
      // The address reveals nothing beyond the addon id, so it needs no permission.
      getRedirectUri: async () => {
        return internalAPI.getAddonRedirectUri();
      },
      startRedirectFlow: async (options: RedirectFlowOptions) => {
        guard?.assertCanUse("external-links", "startRedirectFlow");
        return internalAPI.startAddonRedirectFlow(options);
      },
    },

    query: {
      getClient: () => {
        throw new Error("Direct QueryClient access is not available to addons");
      },
      invalidateQueries: (queryKey: string | string[]) => {
        return internalAPI.invalidateQueries(queryKey);
      },
      refetchQueries: (queryKey: string | string[]) => {
        return internalAPI.refetchQueries(queryKey);
      },
    },

    network: {
      request: requestNetwork,
      // An addon reads only its own approvals, so this needs no permission.
      getApprovedHosts: async () => {
        return internalAPI.getAddonApprovedHosts();
      },
    } as unknown as SDKApiWithoutSecrets["network"],

    toast: {
      success: internalAPI.toastSuccess,
      error: internalAPI.toastError,
      warning: internalAPI.toastWarning,
      info: internalAPI.toastInfo,
    },
  };
}
