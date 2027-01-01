/**
 * Host API interface for addon development
 * Provides comprehensive access to Wealthfolio functionality organized by domain
 */

import type { EventCallback, UnlistenFn } from './types';
import type {
  BudgetSnapshot,
  NewBudgetTarget,
  SpendingEvent,
  EventType,
  SpendingContext,
  Account,
  Activity,
  ActivityBulkMutationRequest,
  ActivityBulkMutationResult,
  ActivityCreate,
  ActivityDetails,
  ActivityImport,
  ActivitySearchResponse,
  ActivityUpdate,
  AccountValuation,
  CheckSnapshotImportResult,
  CashActivitySearchRequest,
  CashActivitySearchResponse,
  ImportActivitiesResult,
  Asset,
  AlternativeAssetHolding,
  AllocationDrift,
  AllocationTarget,
  ContributionLimit,
  DepositsCalculation,
  ExchangeRate,
  ExchangeRateDateQuery,
  ExchangeRateDateResult,
  Goal,
  GoalAllocation,
  Holding,
  ImportMappingData,
  IncomeSummary,
  InternalTransferPairRequest,
  InternalTransferPairResponse,
  MarketDataProviderInfo,
  NewContributionLimit,
  PerformanceResult,
  Quote,
  Settings,
  SimplePerformanceResult,
  SnapshotHoldingInput,
  SnapshotImportResult,
  SnapshotInfo,
  SnapshotInput,
  BudgetGroup,
  BudgetTarget,
  BudgetTargetInput,
  CategorizationRule,
  CategorizationRuleInput,
  SpendCategory,
  SpendCategoryKind,
  SpendingReport,
  SpendingReportRequest,
  SymbolSearchResult,
  TransferMatchCandidate,
  TransferMatchCandidateRequest,
  UpdateAssetProfile,
} from './data-types';

export interface ActivitySearchFilters {
  accountIds?: string | string[];
  activityTypes?: string | string[];
  symbol?: string;
  needsReview?: boolean;
  /** Start date in YYYY-MM-DD format. */
  dateFrom?: string;
  /** End date in YYYY-MM-DD format. */
  dateTo?: string;
  instrumentTypes?: string | string[];
  activityIds?: string | string[];
}

export interface ActivitySort {
  id: string;
  desc?: boolean;
}

/** Select accounts for a portfolio or performance query. */
export type AccountScope =
  | { type: 'all' }
  | { type: 'account'; accountId: string }
  | { type: 'portfolio'; portfolioId: string }
  /** Requires at least one account ID. */
  | { type: 'accounts'; accountIds: string[] };

/**
 * Account management APIs
 */
export interface AccountsAPI {
  /**
   * Get the accounts of the open profile.
   *
   * Archived accounts are left out unless `includeArchived` is `true`; they
   * then come back with `isArchived: true`. An account missing from that full
   * list no longer exists in the open profile.
   *
   * `activities.getAll(accountId)` resolves to an empty list for an archived
   * account, so an empty list does not mean the account has no activities.
   * @param includeArchived Whether to include archived accounts (default `false`)
   * @returns Promise resolving to array of accounts
   */
  getAll(includeArchived?: boolean): Promise<Account[]>;

  /**
   * Create a new account
   * @param account New account data
   * @returns Promise resolving to created account
   */
  create(account: unknown): Promise<Account>;
}

/**
 * Portfolio and holdings APIs
 */
export interface PortfolioAPI {
  /**
   * Get holdings for an account scope.
   * @param scope Account scope, account identifier, or legacy 'TOTAL' for all accounts
   * @returns Promise resolving to array of holdings
   */
  getHoldings(scope: AccountScope | string): Promise<Holding[]>;

  /**
   * Get specific holding information
   * @param accountId Account identifier
   * @param assetId Asset identifier
   * @returns Promise resolving to holding or null if not found
   */
  getHolding(accountId: string, assetId: string): Promise<Holding | null>;

  /**
   * Update portfolio calculations
   * @returns Promise that resolves when update is complete
   */
  update(): Promise<void>;

  /**
   * Recalculate entire portfolio
   * @returns Promise that resolves when recalculation is complete
   */
  recalculate(): Promise<void>;

  /**
   * Get income summary data. Omit the scope to use the default across accounts.
   * @returns Promise resolving to array of income summaries
   */
  getIncomeSummary(scope?: AccountScope): Promise<IncomeSummary[]>;

  /**
   * Get historical valuations
   * @param scope Account scope or account identifier. Omit to select all accounts.
   * @param startDate Optional start date
   * @param endDate Optional end date
   * @returns Promise resolving to array of account valuations
   */
  getHistoricalValuations(
    scope?: AccountScope | string,
    startDate?: string,
    endDate?: string,
  ): Promise<AccountValuation[]>;

  /**
   * Get latest valuations for a set of accounts
   * @param accountIds Array of account identifiers
   * @returns Promise resolving to array of latest account valuations
   */
  getLatestValuations(accountIds: string[]): Promise<AccountValuation[]>;
}

/**
 * Activity management APIs
 */
export interface ActivitiesAPI {
  /**
   * Get activities, optionally filtered by account
   * @param accountId Optional account identifier for filtering
   * @returns Promise resolving to array of activity details
   */
  getAll(accountId?: string): Promise<ActivityDetails[]>;

  /**
   * Search activities with pagination and filters
   * @param page Page number
   * @param pageSize Number of items per page
   * @param filters Filter criteria
   * @param searchKeyword Search keyword
   * @param sort Sort criteria
   * @returns Promise resolving to search response
   */
  search(
    page: number,
    pageSize: number,
    filters: ActivitySearchFilters,
    searchKeyword: string,
    sort?: ActivitySort,
  ): Promise<ActivitySearchResponse>;

  /**
   * Create a new activity
   * @param activity New activity data
   * @returns Promise resolving to created activity
   */
  create(activity: ActivityCreate): Promise<Activity>;

  /**
   * Update an existing activity
   * @param activity Updated activity data
   * @returns Promise resolving to updated activity
   */
  update(activity: ActivityUpdate): Promise<Activity>;

  /**
   * Save multiple activities (create/update/delete) in a single request.
   * @param request Bulk mutation payload
   * @returns Promise resolving to detailed mutation result
   */
  saveMany(request: ActivityBulkMutationRequest): Promise<ActivityBulkMutationResult>;

  /**
   * Import activities from parsed data
   * @param activities Array of activities to import
   * @returns Promise resolving to import result with activities, run ID, and summary
   */
  import(activities: ActivityImport[]): Promise<ImportActivitiesResult>;

  /**
   * Check activities before import (read-only validation/preview)
   * @param activities Array of activities to check
   * @returns Promise resolving to validated activities
   */
  checkImport(activities: ActivityImport[]): Promise<ActivityImport[]>;

  /**
   * Get import mapping configuration for an account
   * @param accountId Account identifier
   * @param contextKind Optional context kind (defaults to 'ACTIVITY')
   * @returns Promise resolving to import mapping data
   */
  getImportMapping(accountId: string, contextKind?: string): Promise<ImportMappingData>;

  /**
   * Save import mapping configuration
   * @param mapping Import mapping data to save
   * @returns Promise resolving to saved mapping data
   */
  saveImportMapping(mapping: ImportMappingData): Promise<ImportMappingData>;

  /**
   * Get the linked pair for a given activity: an internal transfer, or a
   * conversion, whose CONVERSION_OUT row is `transferOut` and CONVERSION_IN
   * row `transferIn`.
   * @param activityId Activity identifier
   * @returns Promise resolving to the pair, or null when the activity is not
   * part of one. Rejects if the activity does not exist.
   */
  getTransferPair(activityId: string): Promise<InternalTransferPairResponse | null>;

  /**
   * Find candidate activities that could be the opposite leg of a transfer
   * @param request Match candidate search criteria
   * @returns Promise resolving to array of candidate matches
   */
  findTransferMatchCandidates(
    request: TransferMatchCandidateRequest,
  ): Promise<TransferMatchCandidate[]>;

  /**
   * Create or update an internal transfer pair, linking two activities via a shared source group
   *
   * Omit both leg ids to create a pair ({@link CreateInternalTransferPairRequest});
   * pass both to update an existing one ({@link UpdateInternalTransferPairRequest}).
   * @param request Transfer pair details
   * @returns Promise resolving to the created/updated transfer pair
   */
  saveTransferPair(
    request: InternalTransferPairRequest,
  ): Promise<InternalTransferPairResponse>;

  /**
   * Link two existing activities together as a transfer pair
   * @param activityAId First activity identifier
   * @param activityBId Second activity identifier
   * @returns Promise resolving to the two linked activities
   */
  linkTransfer(activityAId: string, activityBId: string): Promise<[Activity, Activity]>;

  /**
   * Unlink two activities that were previously paired as a transfer
   * @param activityAId First activity identifier
   * @param activityBId Second activity identifier
   * @returns Promise resolving to the two unlinked activities
   */
  unlinkTransfer(activityAId: string, activityBId: string): Promise<[Activity, Activity]>;
}

/**
 * A cash dividend event returned by a market data provider.
 */
export interface DividendEvent {
  /** Cash paid per share, in `currency`. */
  amount: number;
  date: number; // unix seconds
  /**
   * Currency of `amount`. When the provider names it and `quoteCcy` (or the
   * exchange's currency) is another unit of the same currency, `amount` is
   * converted to `quoteCcy`: a London dividend Yahoo states in pence comes
   * back in GBP for `quoteCcy: 'GBP'`. Absent when the provider does not say.
   */
  currency?: string;
}

export interface FetchDividendsOptions {
  exchangeMic?: string;
  instrumentType?: string;
  quoteCcy?: string;
  providerId?: string;
  startDate?: string;
  endDate?: string;
}

/**
 * Market data and asset APIs
 */
export interface MarketDataAPI {
  /**
   * Search for ticker symbols
   * @param query Search query
   * @returns Promise resolving to array of quote summaries
   */
  searchTicker(query: string): Promise<SymbolSearchResult[]>;

  /**
   * Synchronize historical quotes
   * @returns Promise that resolves when sync is complete
   */
  syncHistory(): Promise<void>;

  /**
   * Synchronize market data for specific assets
   * @param assetIds Array of asset identifiers to sync
   * @param refetchAll Whether to refetch all data
   * @param refetchRecentDays Optional number of recent days to refetch
   * @returns Promise that resolves when sync is complete
   */
  sync(
    assetIds: string[],
    refetchAll: boolean,
    refetchRecentDays?: number,
  ): Promise<void>;

  /**
   * Get market data providers information
   * @returns Promise resolving to array of provider info
   */
  getProviders(): Promise<MarketDataProviderInfo[]>;

  /**
   * Fetch dividend history for a symbol.
   * @param symbol Ticker symbol
   * @returns Promise resolving to array of dividend events
   */
  fetchDividends(
    symbol: string,
    options?: FetchDividendsOptions,
  ): Promise<DividendEvent[]>;
}

/**
 * Asset management APIs
 */
export interface AssetsAPI {
  /**
   * Get asset profile information
   * @param assetId Asset identifier
   * @returns Promise resolving to asset profile
   */
  getProfile(assetId: string): Promise<Asset>;

  /**
   * Update asset profile information
   * @param payload Updated asset profile data
   * @returns Promise resolving to updated asset
   */
  updateProfile(payload: UpdateAssetProfile): Promise<Asset>;

  /**
   * Update asset quote mode (MARKET or MANUAL)
   * @param assetId Asset identifier
   * @param quoteMode New quote mode
   * @returns Promise resolving to updated asset
   */
  updateQuoteMode(assetId: string, quoteMode: string): Promise<Asset>;
}

/**
 * Alternative assets APIs (property, vehicle, collectible, precious metal,
 * liability, other) — net-worth items tracked outside investment accounts.
 * Read-only: creating/editing these is only available in the Wealthfolio UI.
 */
export interface AlternativeAssetsAPI {
  /**
   * Get all alternative asset holdings (with their latest valuations).
   * A liability holding carries `linkedAssetId` when linked to an asset
   * (e.g. a mortgage linked to a property) — the host UI stores this link,
   * addons should treat a linked liability's value as netted against its
   * linked asset rather than double-counted.
   * @returns Promise resolving to array of alternative asset holdings
   */
  getAll(): Promise<AlternativeAssetHolding[]>;
}

/**
 * Allocation target APIs. Read-only: creating/editing targets is only available
 * in the Wealthfolio UI. Each function requires its own `allocation-targets`
 * grant.
 */
export interface AllocationTargetsAPI {
  /**
   * Get the user's allocation targets, archived ones excluded, each with its
   * category weights. Several targets can share a scope.
   * Requires allocation-targets.getAll.
   * @returns Promise resolving to array of allocation targets
   */
  getAll(): Promise<AllocationTarget[]>;

  /**
   * Compare current holdings with a target, by category of the target's
   * taxonomy, over the target's own scope. Values are in the base currency.
   * Runs a live valuation, so call it on demand rather than on a timer.
   * Requires allocation-targets.getDrift.
   * @param targetId Allocation target identifier
   * @returns Promise resolving to the comparison, or null when no live target has this id
   */
  getDrift(targetId: string): Promise<AllocationDrift | null>;
}

/**
 * Quote management APIs
 */
export interface QuotesAPI {
  /**
   * Update quote information
   * @param assetId Asset identifier
   * @param quote Updated quote data
   * @returns Promise that resolves when update is complete
   */
  update(assetId: string, quote: Quote): Promise<void>;

  /**
   * Get quote history for an asset
   * @param assetId Asset identifier
   * @returns Promise resolving to array of quotes
   */
  getHistory(assetId: string): Promise<Quote[]>;
}

interface PerformanceItemQuery {
  itemType: 'account' | 'symbol';
  itemId: string;
  startDate?: string | null;
  endDate?: string | null;
}

/** A performance request for an account scope, an account ID, or a symbol. */
export type PerformanceQuery =
  | (PerformanceItemQuery & { scope?: never })
  | (Pick<PerformanceItemQuery, 'startDate' | 'endDate'> & {
      itemType: 'account';
      scope: AccountScope;
      itemId?: never;
    });

/** Performance calculation APIs. */
export interface PerformanceAPI {
  /** Calculate history for an account ID or a scope of accounts. */
  calculateHistory(
    itemType: 'account',
    itemIdOrScope: string | AccountScope,
    startDate?: string,
    endDate?: string,
  ): Promise<PerformanceResult>;

  // Keep the original overload last so Parameters<T> and typed mock helpers infer it.
  /** Calculate history for an account or symbol ID. */
  calculateHistory(
    itemType: 'account' | 'symbol',
    itemId: string,
    startDate?: string,
    endDate?: string,
  ): Promise<PerformanceResult>;

  /**
   * Calculate performance summary
   * @param args Performance calculation arguments
   * @returns Promise resolving to performance metrics
   */
  calculateSummary(args: PerformanceQuery): Promise<PerformanceResult>;

  // Keep the original overload last for mock inference here as well.
  /** Calculate summary metrics for an account or symbol ID. */
  calculateSummary(args: PerformanceItemQuery): Promise<PerformanceResult>;

  /**
   * Calculate simple performance for multiple accounts
   * @param accountIds Array of account identifiers
   * @returns Promise resolving to array of simple performance metrics
   */
  calculateAccountsSimple(accountIds: string[]): Promise<SimplePerformanceResult[]>;
}

/**
 * Exchange rates APIs
 */
export interface ExchangeRatesAPI {
  /**
   * Get all exchange rates
   * @returns Promise resolving to array of exchange rates
   */
  getAll(): Promise<ExchangeRate[]>;

  /**
   * Update an existing exchange rate
   * @param updatedRate Updated exchange rate data
   * @returns Promise resolving to updated exchange rate
   */
  update(updatedRate: ExchangeRate): Promise<ExchangeRate>;

  /**
   * Add a new exchange rate
   * @param newRate New exchange rate data (without ID)
   * @returns Promise resolving to created exchange rate
   */
  add(newRate: Omit<ExchangeRate, 'id'>): Promise<ExchangeRate>;

  /**
   * Look up historical exchange rates for a batch of (currency pair, date) requests.
   * Dates must use YYYY-MM-DD. Resolution follows Wealthfolio's core FX rules,
   * including currency normalization, inverse or triangulated paths, nearest
   * available quotes, and the existing latest-rate fallback.
   * Never rejects for an individual unresolvable pair — each result carries
   * either a rate or an error, so one bad pair doesn't fail the whole batch.
   * @param pairs Currency pairs and dates to resolve
   * @returns Promise resolving to one result per requested pair, in the same order
   */
  getRatesForDates(pairs: ExchangeRateDateQuery[]): Promise<ExchangeRateDateResult[]>;
}

/**
 * Spending APIs
 * Lets addons read spending reports and categorized cash activities, and
 * classify activities through Wealthfolio's categorization-rules engine.
 */
export interface SpendingAPI {
  /** Effective Spending enrollment. Requires spending.getContext. Never enrolls accounts. */
  getContext(): Promise<SpendingContext>;
  /** Pure native budget snapshot (default or YYYY-MM). Requires spending.getBudget. */
  getBudget(periodKey?: string): Promise<BudgetSnapshot>;
  /** Stored event definitions, independent of transaction availability. Requires spending.getEvents. */
  getEvents(): Promise<SpendingEvent[]>;
  /** Event type metadata. Requires spending.getEventTypes. */
  getEventTypes(): Promise<EventType[]>;
  /** Explicit high-risk activities.assignCategory grant. Protects splits; uses native manual provenance. */
  assignCategory(
    activityId: string,
    kind: SpendCategoryKind,
    categoryId: string,
  ): Promise<void>;
  /** Explicit high-risk activities.unassignCategory grant. Does not clear split allocations. */
  unassignCategory(activityId: string, kind: SpendCategoryKind): Promise<void>;
  /** Explicit high-risk activities.setEvent grant. Null explicitly untags; event dates do not restrict assignment. */
  setEvent(activityId: string, eventId: string | null): Promise<void>;
  /** Explicit high-risk budgets.upsertBudgetTarget grant. Defaults affect every inheriting month, including historical months; monthly overrides win. */
  upsertBudgetTarget(
    target: NewBudgetTarget,
    periodKey?: string,
  ): Promise<BudgetSnapshot>;

  /**
   * Whether the user has Spending enabled. Rules and categories still work
   * when it's off, but re-running rules is a no-op until the user opts an
   * account in — check this to explain a `rerunRules()` result of 0.
   * @returns Promise resolving to whether Spending is enabled
   */
  isEnabled(): Promise<boolean>;

  /**
   * Search activities from accounts enabled for Spending, including their
   * cash-flow bucket, category assignments, splits, and spending amounts.
   * Requires the high-risk `activities.searchCashActivities` permission.
   * @param request Search filters, sort, and pagination
   * @returns Promise resolving to a page of enriched cash activities
   */
  searchCashActivities(
    request: CashActivitySearchRequest,
  ): Promise<CashActivitySearchResponse>;

  /**
   * Get aggregate spending, income, and saving totals and category breakdowns
   * for a date range. Amounts use the returned `baseCurrency`, with exchange
   * rates taken at each period's end.
   * @param request Inclusive RFC3339 date range and optional spending-account filter
   * @returns Promise resolving to the spending report
   */
  getReport(request: SpendingReportRequest): Promise<SpendingReport>;

  /**
   * List selectable spend categories, flattened with a display path.
   * @param kind Restrict to one taxonomy. Omit to get all three (expense, income, saving).
   * @returns Promise resolving to array of spend categories
   */
  getCategories(kind?: SpendCategoryKind): Promise<SpendCategory[]>;

  /**
   * List this addon's own categorization rules (those created via `saveRule`).
   * A rule the user changed in Wealthfolio to match a payee is left out.
   * @returns Promise resolving to array of categorization rules
   */
  getRules(): Promise<CategorizationRule[]>;

  /**
   * Create or update a categorization rule identified by `rule.ruleKey`.
   * Calling this again with the same ruleKey updates the existing rule
   * in place instead of creating a duplicate. Rejects when the user changed
   * this rule in Wealthfolio to match a payee; their rule stays as it is.
   * @param rule Rule definition
   * @returns Promise resolving to the created or updated rule
   */
  saveRule(rule: CategorizationRuleInput): Promise<CategorizationRule>;

  /**
   * Delete the rule previously created with this ruleKey. No-op if absent.
   * Also deletes it when the user changed it in Wealthfolio to match a payee.
   * @param ruleKey The stable key passed to a prior saveRule call
   * @returns Promise that resolves once the rule is deleted (or confirmed absent)
   */
  deleteRule(ruleKey: string): Promise<void>;

  /**
   * Re-run all categorization rules. Pass false to overwrite existing
   * rule/AI/history/import-assigned categories too — the default only fills in
   * currently uncategorized activities. Manual assignments are always
   * preserved.
   * @param onlyUncategorized Defaults to true
   * @returns Promise resolving to the number of activities matched by a rule
   */
  rerunRules(onlyUncategorized?: boolean): Promise<number>;
}

/**
 * Budgets APIs
 * Read and write the user's native monthly spending budgets (the same targets
 * the Budget page edits). Requires the `budgets` permission.
 */
export interface BudgetsAPI {
  /**
   * List the budget groups. Empty while Spending is disabled.
   * @returns Promise resolving to the budget groups
   */
  getGroups(): Promise<BudgetGroup[]>;

  /**
   * List the targets stored for one period. Empty while Spending is disabled.
   * @param periodKey `"default"` (every month) or a `"YYYY-MM"` month
   * @returns Promise resolving to that period's targets (month overrides only
   * for a month — resolve against `"default"` for the effective amount)
   */
  getTargets(periodKey: string): Promise<BudgetTarget[]>;

  /**
   * Create or update targets of one period in a single transaction. Each
   * target is matched by its category (or group, for a buffer), so writing
   * the same values again changes nothing — a year of targets is twelve
   * idempotent calls. A category may appear once per call.
   * @param periodKey `"default"` or a `"YYYY-MM"` month
   * @param targets Targets to upsert; targets read with `getTargets` can be
   * passed back as they are (their stored fields are ignored)
   * @returns Promise resolving to every target now stored for the period;
   * empty while Spending is disabled, like `getTargets`. Without the
   * `getTargets` grant, only the targets this call wrote
   */
  setTargets(
    periodKey: string,
    targets: (BudgetTargetInput | BudgetTarget)[],
  ): Promise<BudgetTarget[]>;

  /**
   * Delete targets of one period. Every id must belong to `periodKey`;
   * otherwise nothing is deleted and the promise rejects.
   * @param periodKey The period the targets belong to
   * @param ids Target ids from `getTargets` / `setTargets`
   */
  deleteTargets(periodKey: string, ids: string[]): Promise<void>;
}

/**
 * Contribution limits APIs
 */
export interface ContributionLimitsAPI {
  /**
   * Get all contribution limits
   * @returns Promise resolving to array of contribution limits
   */
  getAll(): Promise<ContributionLimit[]>;

  /**
   * Create a new contribution limit
   * @param newLimit New contribution limit data
   * @returns Promise resolving to created contribution limit
   */
  create(newLimit: NewContributionLimit): Promise<ContributionLimit>;

  /**
   * Update an existing contribution limit
   * @param id Contribution limit identifier
   * @param updatedLimit Updated contribution limit data
   * @returns Promise resolving to updated contribution limit
   */
  update(id: string, updatedLimit: NewContributionLimit): Promise<ContributionLimit>;

  /**
   * Calculate deposits for a specific contribution limit
   * @param limitId Contribution limit identifier
   * @returns Promise resolving to deposits calculation
   */
  calculateDeposits(limitId: string): Promise<DepositsCalculation>;
}

/**
 * Goals management APIs
 */
export interface GoalsAPI {
  /**
   * Get all goals
   * @returns Promise resolving to array of goals
   */
  getAll(): Promise<Goal[]>;

  /**
   * Create a new goal
   * @param goal New goal data
   * @returns Promise resolving to created goal
   */
  create(goal: unknown): Promise<Goal>;

  /**
   * Update an existing goal's editable inputs. Health, progress and projection
   * summary fields are calculated by the host; values supplied for them are ignored.
   * @param goal Updated goal data
   * @returns Promise resolving to updated goal
   */
  update(goal: Goal): Promise<Goal>;

  /**
   * Get funding rules for a goal
   * @param goalId Goal ID
   * @returns Promise resolving to array of funding rules
   */
  getFunding(goalId: string): Promise<GoalAllocation[]>;

  /**
   * Get funding rules across all goals
   * @deprecated Use getAll() and getFunding(goalId). This compatibility shim will be removed in a future major version.
   * @returns Promise resolving to array of funding rules
   */
  getAllocations(): Promise<GoalAllocation[]>;

  /**
   * Save funding rules for a goal
   * @param goalId Goal ID
   * @param rules Array of funding rule inputs
   * @returns Promise resolving to saved rules
   */
  saveFunding(goalId: string, rules: GoalAllocation[]): Promise<GoalAllocation[]>;

  /**
   * Save funding rules grouped by goalId
   * @deprecated Use saveFunding(goalId, rules). This compatibility shim will be removed in a future major version.
   * @param allocations Array of funding rules
   * @returns Promise resolving when funding rules are saved
   */
  updateAllocations(allocations: GoalAllocation[]): Promise<void>;
}

/**
 * Application settings APIs
 */
export interface SettingsAPI {
  /**
   * Get application settings
   * @returns Promise resolving to settings
   */
  get(): Promise<Settings>;

  /**
   * Update application settings
   * @param settingsUpdate Updated settings data
   * @returns Promise resolving to updated settings
   */
  update(settingsUpdate: Partial<Settings>): Promise<Settings>;

  /**
   * Create database backup
   * @returns Promise resolving to backup file information
   */
  backupDatabase(): Promise<{ filename: string }>;
}

/**
 * File operations APIs
 */
export interface FilesAPI {
  /**
   * Open CSV file dialog
   * @returns Promise resolving to file path(s) or null if cancelled
   */
  openCsvDialog(): Promise<null | string | string[]>;

  /**
   * Open file save dialog
   * @param fileContent File content to save
   * @param fileName Default file name
   * @returns Promise resolving to save result
   */
  openSaveDialog(
    fileContent: Uint8Array | Blob | string,
    fileName: string,
  ): Promise<unknown>;
}

/**
 * Secrets management APIs
 * Provides secure storage for addon secrets using the system keyring
 * Each addon can only access its own secrets
 * Windows values up to 1 MiB of UTF-8 data are transparently chunked by the host.
 * The system credential store's available capacity may impose a lower limit.
 * Reads reject incomplete chunked values; callers never receive partial data.
 * Host errors may carry a stable `code` property, including `SECRET_TOO_LARGE`
 * and `SECRET_STORE_UNAVAILABLE`. Error messages are localized; do not parse them.
 */
export interface SecretsAPI {
  /**
   * Store a secret value for this addon
   * @param key Secret key identifier
   * @param value Secret value to store
   * @returns Promise that resolves when secret is stored
   */
  set(key: string, value: string): Promise<void>;

  /**
   * Retrieve a secret value for this addon
   * @param key Secret key identifier
   * @returns Promise resolving to secret value or null if not found
   */
  get(key: string): Promise<string | null>;

  /**
   * Delete a secret for this addon
   * @param key Secret key identifier
   * @returns Promise that resolves when secret is deleted
   */
  delete(key: string): Promise<void>;
}

/**
 * Storage APIs
 * Durable per-addon key-value storage (SQLite-backed on the host).
 * Values are opaque strings owned by the addon; storage survives addon
 * updates and is removed on uninstall. Each addon can only access its own
 * storage. Use this instead of `localStorage`, which is unavailable in the
 * sandboxed (opaque-origin) iframe.
 *
 * Keys are ≤ 128 characters from the charset `[A-Za-z0-9_.:-]`. Values are
 * capped at roughly 250 KB each (the storage replicates across a user's paired
 * devices, which bounds per-item size); `set` rejects an oversized value. Use
 * many small keys rather than one large blob, and keep device-local caches out
 * of storage.
 */
export interface StorageAPI {
  /**
   * Retrieve a stored value for this addon
   * @param key Storage key identifier
   * @returns Promise resolving to the stored value or null if not found
   */
  get(key: string): Promise<string | null>;

  /**
   * Store a value for this addon
   * @param key Storage key identifier
   * @param value Value to store
   * @returns Promise that resolves when the value is stored
   */
  set(key: string, value: string): Promise<void>;

  /**
   * Delete a stored value for this addon
   * @param key Storage key identifier
   * @returns Promise that resolves when the value is deleted
   */
  delete(key: string): Promise<void>;
}

/**
 * Logger APIs
 * Provides logging functionality with automatic addon prefix
 * All log messages will be prefixed with the addon ID for easy identification
 */
export interface LoggerAPI {
  /**
   * Log an error message
   * @param message Error message to log
   */
  error(message: string): void;

  /**
   * Log an info message
   * @param message Info message to log
   */
  info(message: string): void;

  /**
   * Log a warning message
   * @param message Warning message to log
   */
  warn(message: string): void;

  /**
   * Log a trace message (for detailed debugging)
   * @param message Trace message to log
   */
  trace(message: string): void;

  /**
   * Log a debug message
   * @param message Debug message to log
   */
  debug(message: string): void;
}

/**
 * Event listeners APIs
 */
export interface EventsAPI {
  /**
   * Import file events
   */
  import: {
    /**
     * Listen for import file drop hover events
     * @param handler Event handler
     * @returns Promise resolving to unlisten function
     */
    onDropHover<T>(handler: EventCallback<T>): Promise<UnlistenFn>;

    /**
     * Listen for import file drop events
     * @param handler Event handler
     * @returns Promise resolving to unlisten function
     */
    onDrop<T>(handler: EventCallback<T>): Promise<UnlistenFn>;

    /**
     * Listen for import file drop cancelled events
     * @param handler Event handler
     * @returns Promise resolving to unlisten function
     */
    onDropCancelled<T>(handler: EventCallback<T>): Promise<UnlistenFn>;
  };

  /**
   * Portfolio events
   */
  portfolio: {
    /**
     * Listen for portfolio update start events
     * @param handler Event handler
     * @returns Promise resolving to unlisten function
     */
    onUpdateStart<T>(handler: EventCallback<T>): Promise<UnlistenFn>;

    /**
     * Listen for portfolio update complete events
     * @param handler Event handler
     * @returns Promise resolving to unlisten function
     */
    onUpdateComplete<T>(handler: EventCallback<T>): Promise<UnlistenFn>;

    /**
     * Listen for portfolio update error events
     * @param handler Event handler
     * @returns Promise resolving to unlisten function
     */
    onUpdateError<T>(handler: EventCallback<T>): Promise<UnlistenFn>;
  };

  /**
   * Market sync events
   */
  market: {
    /**
     * Listen for market sync start events
     * @param handler Event handler
     * @returns Promise resolving to unlisten function
     */
    onSyncStart<T>(handler: EventCallback<T>): Promise<UnlistenFn>;

    /**
     * Listen for market sync complete events
     * @param handler Event handler
     * @returns Promise resolving to unlisten function
     */
    onSyncComplete<T>(handler: EventCallback<T>): Promise<UnlistenFn>;
  };
}

/**
 * Navigation APIs
 */
export interface NavigationAPI {
  /**
   * Navigate to a route in the application
   * @param route The route path to navigate to
   * @returns Promise that resolves when navigation is complete
   */
  navigate(route: string): Promise<void>;

  /**
   * Open an HTTPS page in the user's default browser.
   *
   * Requires the `external-links` permission. The URL must be absolute, use
   * `https:`, carry no credentials, and point to a host the user approved in
   * the manifest's `network` section: exact hosts only; wildcard entries are
   * ignored. Local hosts and IP addresses are refused.
   *
   * Each call asks the user to confirm, showing the addon name and the host
   * (with its port when not 443), and the host opens the page from that click.
   * Only one request can wait for confirmation at a time. Calls made before
   * the addon has finished loading, such as from `enable()`, once it is
   * stopping, or while Wealthfolio cannot show the dialog are refused.
   * @param url The absolute HTTPS URL to open
   * @returns Promise that resolves once the user confirmed and the host handed
   * the URL on. On desktop the system launcher received it; on web the browser
   * was only asked to open a tab, which a popup blocker can still stop. It
   * rejects when the addon is loading or stopping, the dialog cannot be shown,
   * the user declines, or another request is already waiting. Keep a fallback
   * such as showing the link with a copy button, even after the call resolves.
   */
  openExternal(url: string): Promise<void>;

  /**
   * The address a sign-in provider, or the relay page you host, must send the
   * user back to: `wealthfolio://addon/<addon-id>/callback` in the desktop app,
   * `<instance-origin>/addon-callback/<addon-id>` on the web build, with the
   * scheme the instance is served on. Providers that require HTTPS cannot
   * redirect to an instance served over plain HTTP.
   * @returns Promise with the exact callback address for this addon
   */
  getRedirectUri(): Promise<string>;

  /**
   * Open a provider sign-in page and wait for its redirect back to this addon.
   * Works in the desktop app and on the web build; the mobile app refuses it.
   * On the web build, the provider must answer in the query string and the
   * user must register their instance's `getRedirectUri()` with it.
   *
   * Requires the `external-links` permission. The URL goes through the same
   * checks and the same user confirmation as `openExternal`; the dialog also
   * says that the result comes back to this addon. Before the page opens, the
   * host remembers this addon, the profile session and the expected `state`.
   * The provider, or the relay page you host, must then open
   * `getRedirectUri()` with the `state` and either `code` or `error` in the
   * query string. Only a callback with the exact route and the same `state`
   * is delivered, once, to this addon alone.
   *
   * One flow waits per addon: a new call replaces the previous one, which then
   * rejects and no longer accepts its callback.
   * @param options.url The absolute HTTPS URL of the provider sign-in page
   * @param options.state The OAuth `state` sent to the provider: 16 to 512
   * characters among `A-Z a-z 0-9 . _ ~ -`. Generate it randomly for each call.
   * @returns Promise with the callback's `state`, `code`, `error` and
   * `errorDescription` (`error_description`). It rejects when the addon is
   * loading or stopping, the dialog cannot be shown, the user declines, the
   * flow is replaced, the addon stops or reloads, the profile locks or has
   * expired when the callback arrives, or no callback arrives within 10
   * minutes. Keep a fallback such as pasting the callback address by hand.
   * Public OAuth clients should use PKCE with `S256` with their provider.
   */
  startRedirectFlow(options: RedirectFlowOptions): Promise<RedirectFlowResult>;
}

/**
 * Options for `navigation.startRedirectFlow`
 */
export interface RedirectFlowOptions {
  /** Absolute HTTPS URL of the provider sign-in page */
  url: string;
  /** OAuth `state` the provider sends back unchanged */
  state: string;
}

/**
 * Parsed callback delivered by `navigation.startRedirectFlow`
 */
export interface RedirectFlowResult {
  /** Authorization code, when the sign-in succeeded */
  code?: string;
  /** The `state` of the flow, as sent to the provider */
  state: string;
  /** Error code, when the provider reports a failure */
  error?: string;
  /** Error description from the provider (`error_description`) */
  errorDescription?: string;
}

/**
 * Toast notification APIs
 * Allows addons to show toast notifications using the host application's toast system
 */
export interface ToastAPI {
  /**
   * Show a success toast
   * @param message Message to display
   */
  success(message: string): void;

  /**
   * Show an error toast
   * @param message Message to display
   */
  error(message: string): void;

  /**
   * Show a warning toast
   * @param message Message to display
   */
  warning(message: string): void;

  /**
   * Show an info toast
   * @param message Message to display
   */
  info(message: string): void;
}

/**
 * Query management APIs for React Query integration
 */
export interface QueryAPI {
  /**
   * Get the QueryClient scoped to this addon sandbox. Its invalidate/refetch
   * operations are mirrored to the host, but its cache is not shared with the
   * main application or other addons.
   * @returns The addon-scoped QueryClient instance
   */
  getClient(): unknown; // QueryClient from @tanstack/react-query

  /**
   * Invalidate queries by key
   * @param queryKey The query key to invalidate
   */
  invalidateQueries(queryKey: string | string[]): void;

  /**
   * Refetch queries by key
   * @param queryKey The query key to refetch
   */
  refetchQueries(queryKey: string | string[]): void;
}

export interface NetworkRequest {
  url: string;
  method?: 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE' | 'HEAD';
  headers?: Record<string, string>;
  body?: string;
  auth?: NetworkAuth;
  /**
   * HTTP timeout through response-body completion, excluding the preceding DNS lookup.
   * Positive integer seconds; defaults to 10 and is capped server-side at 120.
   */
  timeoutSecs?: number;
}

export interface NetworkResponse {
  status: number;
  headers: Record<string, string>;
  body: string;
}

export interface NetworkAuth {
  /**
   * Authorization scheme. For `basic`, the stored secret must be the
   * base64-encoded `user:pass` value.
   */
  type: 'bearer' | 'basic';
  secretKey: string;
}

export interface NetworkAPI {
  /**
   * Send a brokered HTTPS request to a host declared in the addon manifest.
   *
   * The host must also be approved by the user. Otherwise the call rejects
   * with an error whose `code` property is `ADDON_HOST_NOT_APPROVED`, in the
   * desktop app and on the web build. A host missing from
   * `network.allowedHosts` gets the same refusal, but the user cannot approve
   * it. Error messages are localized; read the `code`, not the message.
   */
  request(request: NetworkRequest): Promise<NetworkResponse>;

  /**
   * The entries of the manifest's `network.allowedHosts` that the user
   * approved, wildcard entries included, in the form Wealthfolio stores them:
   * trimmed, lowercase, without a trailing dot, sorted and without duplicates.
   * An addon loaded from a dev server has all its declared hosts approved.
   *
   * Wealthfolio reloads every addon after the user saves host approvals, so
   * reading this once when the addon loads is enough. On the web build,
   * approvals saved in another browser tab reach the addon once its own tab
   * reloads; requests always use the saved approvals. Older Wealthfolio
   * versions reject the call with `Unknown addon host API method
   * 'network.getApprovedHosts'`; treat that as "unknown".
   * @returns Promise with the approved hosts, empty when none is approved
   */
  getApprovedHosts(): Promise<string[]>;
}

/**
 * Snapshot management APIs
 * For accounts using HOLDINGS tracking mode
 */
export interface SnapshotsAPI {
  getAll(accountId: string, dateFrom?: string, dateTo?: string): Promise<SnapshotInfo[]>;
  getByDate(accountId: string, date: string): Promise<Holding[]>;
  save(
    accountId: string,
    holdings: SnapshotHoldingInput[],
    cashBalances: Record<string, string>,
    snapshotDate?: string,
  ): Promise<void>;
  checkImport(
    accountId: string,
    snapshots: SnapshotInput[],
  ): Promise<CheckSnapshotImportResult>;
  importSnapshots(
    accountId: string,
    snapshots: SnapshotInput[],
  ): Promise<SnapshotImportResult>;
  delete(accountId: string, date: string): Promise<void>;
}

/**
 * Comprehensive Host API interface providing access to all Wealthfolio functionality
 * Organized by functional domains for better discoverability and maintainability
 */
export interface HostAPI {
  /** Account management operations */
  accounts: AccountsAPI;

  /** Portfolio and holdings operations */
  portfolio: PortfolioAPI;

  /** Activity management operations */
  activities: ActivitiesAPI;

  /** Market data operations */
  market: MarketDataAPI;

  /** Asset management operations */
  assets: AssetsAPI;

  /** Alternative assets (property, vehicle, liability, ...) operations */
  alternativeAssets: AlternativeAssetsAPI;

  /** Allocation targets and how holdings compare to them (read-only) */
  allocationTargets: AllocationTargetsAPI;

  /** Quote management operations */
  quotes: QuotesAPI;

  /** Performance calculation operations */
  performance: PerformanceAPI;

  /** Exchange rates operations */
  exchangeRates: ExchangeRatesAPI;

  /** Spend categorization operations */
  spending: SpendingAPI;

  /** Native monthly budget operations */
  budgets: BudgetsAPI;

  /** Contribution limits operations */
  contributionLimits: ContributionLimitsAPI;

  /** Goals management operations */
  goals: GoalsAPI;

  /** Application settings operations */
  settings: SettingsAPI;

  /** File operations */
  files: FilesAPI;

  /** Snapshot management for HOLDINGS mode accounts */
  snapshots: SnapshotsAPI;

  /** Secrets management */
  secrets: SecretsAPI;

  /** Durable per-addon key-value storage */
  storage: StorageAPI;

  /** Logger operations */
  logger: LoggerAPI;

  /** Event listeners */
  events: EventsAPI;

  /** Navigation operations */
  navigation: NavigationAPI;

  /** React Query operations */
  query: QueryAPI;

  /** Brokered external network operations */
  network: NetworkAPI;

  /** Toast notification operations */
  toast: ToastAPI;
}
