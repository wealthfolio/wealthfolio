/**
 * Comprehensive data types for Wealthfolio addons
 * These types mirror the main application types to ensure compatibility
 */

// Canonical activity types (closed set of 14)
export const ActivityType = {
  BUY: 'BUY',
  SELL: 'SELL',
  SPLIT: 'SPLIT',
  DIVIDEND: 'DIVIDEND',
  INTEREST: 'INTEREST',
  DEPOSIT: 'DEPOSIT',
  WITHDRAWAL: 'WITHDRAWAL',
  TRANSFER_IN: 'TRANSFER_IN',
  TRANSFER_OUT: 'TRANSFER_OUT',
  FEE: 'FEE',
  TAX: 'TAX',
  CREDIT: 'CREDIT',
  ADJUSTMENT: 'ADJUSTMENT',
  UNKNOWN: 'UNKNOWN',
} as const;

export type ActivityType = (typeof ActivityType)[keyof typeof ActivityType];

// Array of all activity types for iteration
export const ACTIVITY_TYPES = [
  'BUY',
  'SELL',
  'SPLIT',
  'DIVIDEND',
  'INTEREST',
  'DEPOSIT',
  'WITHDRAWAL',
  'TRANSFER_IN',
  'TRANSFER_OUT',
  'FEE',
  'TAX',
  'CREDIT',
  'ADJUSTMENT',
  'UNKNOWN',
] as const;

// Activity status for lifecycle management
export const ActivityStatus = {
  POSTED: 'POSTED',
  PENDING: 'PENDING',
  DRAFT: 'DRAFT',
  VOID: 'VOID',
} as const;

export type ActivityStatus = (typeof ActivityStatus)[keyof typeof ActivityStatus];

// Known subtypes for UI
export const ACTIVITY_SUBTYPES = {
  // Dividend subtypes
  DRIP: 'DRIP',
  QUALIFIED: 'QUALIFIED',
  ORDINARY: 'ORDINARY',
  RETURN_OF_CAPITAL: 'RETURN_OF_CAPITAL',
  DIVIDEND_IN_KIND: 'DIVIDEND_IN_KIND',

  // Interest subtypes
  STAKING_REWARD: 'STAKING_REWARD',
  LENDING_INTEREST: 'LENDING_INTEREST',
  COUPON: 'COUPON',

  // Split subtypes
  REVERSE_SPLIT: 'REVERSE_SPLIT',

  // Option subtypes
  OPTION_OPEN: 'OPTION_OPEN',
  OPTION_CLOSE: 'OPTION_CLOSE',
  OPTION_EXPIRE: 'OPTION_EXPIRE',
  OPTION_ASSIGNMENT: 'OPTION_ASSIGNMENT',
  OPTION_EXERCISE: 'OPTION_EXERCISE',

  // Fee subtypes
  MANAGEMENT_FEE: 'MANAGEMENT_FEE',
  ADR_FEE: 'ADR_FEE',
  INTEREST_CHARGE: 'INTEREST_CHARGE',

  // Tax subtypes
  WITHHOLDING: 'WITHHOLDING',
  NRA_WITHHOLDING: 'NRA_WITHHOLDING',

  // Credit subtypes
  FEE_REFUND: 'FEE_REFUND',
  TAX_REFUND: 'TAX_REFUND',
  BONUS: 'BONUS',
  ADJUSTMENT: 'ADJUSTMENT',
  REBATE: 'REBATE',
  REVERSAL: 'REVERSAL',

  // Liability subtypes
  LIABILITY_INTEREST_ACCRUAL: 'LIABILITY_INTEREST_ACCRUAL',
  LIABILITY_PRINCIPAL_PAYMENT: 'LIABILITY_PRINCIPAL_PAYMENT',

  // Adjustment subtypes: the two rows of an in-kind conversion
  CONVERSION_OUT: 'CONVERSION_OUT',
  CONVERSION_IN: 'CONVERSION_IN',
} as const;

export type ActivitySubtype = (typeof ACTIVITY_SUBTYPES)[keyof typeof ACTIVITY_SUBTYPES];

// Asset kinds for behavior classification
export const AssetKind = {
  INVESTMENT: 'INVESTMENT',
  PROPERTY: 'PROPERTY',
  VEHICLE: 'VEHICLE',
  COLLECTIBLE: 'COLLECTIBLE',
  PRECIOUS_METAL: 'PRECIOUS_METAL',
  PRIVATE_EQUITY: 'PRIVATE_EQUITY',
  LIABILITY: 'LIABILITY',
  OTHER: 'OTHER',
  FX: 'FX',
} as const;

export type AssetKind = (typeof AssetKind)[keyof typeof AssetKind];

// QuoteMode: How an asset's price is determined
export const QuoteMode = {
  MARKET: 'MARKET',
  MANUAL: 'MANUAL',
} as const;

export type QuoteMode = (typeof QuoteMode)[keyof typeof QuoteMode];

export const DataSource = {
  YAHOO: 'YAHOO',
  MANUAL: 'MANUAL',
} as const;

export type DataSource = (typeof DataSource)[keyof typeof DataSource];

export const AccountType = {
  SECURITIES: 'SECURITIES',
  CASH: 'CASH',
  CREDIT_CARD: 'CREDIT_CARD',
  CRYPTOCURRENCY: 'CRYPTOCURRENCY',
} as const;

export type AccountType = (typeof AccountType)[keyof typeof AccountType];

export const HoldingType = {
  CASH: 'cash',
  SECURITY: 'security',
  ALTERNATIVE_ASSET: 'AlternativeAsset',
} as const;

export type HoldingType = (typeof HoldingType)[keyof typeof HoldingType];

export type ImportRequiredField = 'symbol' | 'quantity' | 'price' | 'date' | 'type';

// Core data types
export interface Account {
  id: string;
  name: string;
  accountType: AccountType;
  group?: string;
  currency: string;
  isDefault: boolean;
  isActive: boolean;
  isArchived: boolean;
  trackingMode: 'TRANSACTIONS' | 'HOLDINGS' | 'NOT_SET';
  createdAt: Date;
  updatedAt: Date;
  platformId?: string;
  accountNumber?: string;
  meta?: string;
  provider?: string;
  providerAccountId?: string;
}

/**
 * Activity interface matching the v3 backend model
 */
export interface Activity {
  // Identity
  id: string;
  accountId: string;
  assetId?: string; // NOW OPTIONAL for pure cash events

  // Classification
  activityType: string; // Canonical type (closed set of 14)
  activityTypeOverride?: string; // User override (never touched by sync)
  sourceType?: string; // Raw provider label (REI, DIV, etc.)
  subtype?: string; // Semantic variation (DRIP, STAKING_REWARD, etc.)
  status: ActivityStatus;

  // Timing
  activityDate: string; // ISO timestamp (UTC)
  settlementDate?: string;

  // Quantities (strings to preserve decimal precision)
  quantity?: string | null;
  unitPrice?: string | null;
  amount?: string | null;
  fee?: string | null;
  tax?: string | null;
  currency: string;
  fxRate?: string | null;

  // Metadata
  notes?: string;
  /**
   * The statement's text, such as a bank's transaction description. Set by
   * whoever creates the activity (an import, an add-on, the user) and editable
   * like `notes`, the user's own text. A later import does not overwrite it.
   */
  description?: string | null;
  metadata?: Record<string, unknown>;

  // Source identity
  sourceSystem?: string; // SNAPTRADE, PLAID, MANUAL, CSV
  sourceRecordId?: string;
  sourceGroupId?: string;
  idempotencyKey?: string;
  importRunId?: string;

  // Sync flags
  isUserModified: boolean; // User edited; sync protects economics
  needsReview: boolean; // Needs user review (low confidence, etc.)

  // Audit
  createdAt: string;
  updatedAt: string;
}

/**
 * Helper to get effective type (respects user override)
 */
export function getEffectiveType(activity: Activity): string {
  return activity.activityTypeOverride ?? activity.activityType;
}

/**
 * Check if activity has user override
 */
export function hasUserOverride(activity: Activity): boolean {
  return (
    activity.activityTypeOverride !== undefined && activity.activityTypeOverride !== null
  );
}

export interface ActivityDetails {
  id: string;
  activityType: ActivityType;
  subtype?: string | null;
  status?: ActivityStatus;
  /** RFC 3339 timestamp in UTC, e.g. `2026-11-30T00:00:00+00:00`. */
  date: string;
  quantity: string | null;
  unitPrice: string | null;
  amount: string | null;
  fee: string | null;
  tax?: string | null;
  currency: string;
  needsReview: boolean;
  comment?: string;
  /** The source's statement text; `comment` is the user's note. */
  description?: string | null;
  fxRate?: string | null;
  /** RFC 3339 timestamp in UTC. */
  createdAt: string;
  assetId: string;
  /** RFC 3339 timestamp in UTC. */
  updatedAt: string;
  accountId: string;
  accountName: string;
  accountCurrency: string;
  assetSymbol: string;
  assetName?: string;
  assetQuoteMode?: QuoteMode;
  exchangeMic?: string;
  // Sync/source metadata
  sourceSystem?: string;
  sourceRecordId?: string;
  idempotencyKey?: string;
  importRunId?: string;
  isUserModified?: boolean;
  metadata?: Record<string, unknown>;
  subRows?: ActivityDetails[];
}

export interface ActivitySearchResponse {
  data: ActivityDetails[];
  meta: {
    totalRowCount: number;
  };
}

export interface AssetResolutionInput {
  id?: string;
  symbol?: string;
  exchangeMic?: string;
  kind?: string;
  name?: string;
  /** Pricing of an asset the save creates. A stored asset keeps its own. */
  quoteMode?: QuoteMode;
  quoteCcy?: string;
  instrumentType?: string;
  providerId?: string;
  providerSymbol?: string;
}

/** @deprecated Use AssetResolutionInput. */
export type SymbolInput = AssetResolutionInput;

export interface ActivityCreate {
  id?: string;
  accountId: string;
  activityType: string;
  subtype?: string | null;
  activityDate: string | Date;
  sourceGroupId?: string;
  asset?: AssetResolutionInput;
  /** @deprecated Use asset. */
  symbol?: AssetResolutionInput;
  quantity?: string | number | null;
  unitPrice?: string | number | null;
  amount?: string | number | null;
  currency?: string;
  fee?: string | number | null;
  tax?: string | number | null;
  status?: ActivityStatus;
  needsReview?: boolean;
  comment?: string | null;
  /**
   * The statement's text for the activity, such as a bank's transaction
   * description. Any creator may set it; `comment` is the user's own note.
   * Both can be edited later. Once it or `payee` is non-blank, `comment` no
   * longer tells two otherwise identical activities apart, and the second is
   * refused as a duplicate: if only `comment` tells yours apart, leave both
   * out.
   */
  description?: string | null;
  /**
   * The other party's name as the source gives it, up to 200 characters. Set
   * it only when the source has it on its own, apart from the description.
   * In accounts that use Spending, Wealthfolio uses it to find or create the
   * transaction's payee, unless a rule that sets a payee matches. Linked
   * transfers and other transactions outside spending, income and saving get
   * none, and a payee the user set or cleared by hand stays. This runs in the
   * background after the write returns, so the payee may not show yet. Once
   * it or `description` is non-blank, `comment` no longer tells two otherwise
   * identical activities apart: see `description`.
   */
  payee?: string | null;
  fxRate?: string | number | null;
  metadata?: string | Record<string, unknown>;
}

export interface ActivityUpdate {
  id: string;
  accountId: string;
  activityType: string;
  subtype?: string | null;
  activityDate: string | Date;
  sourceGroupId?: string;
  /** Omit to preserve the current asset; pass an empty object to clear it. */
  asset?: AssetResolutionInput;
  /** @deprecated Use asset. */
  symbol?: AssetResolutionInput;
  quantity?: string | number | null;
  unitPrice?: string | number | null;
  amount?: string | number | null;
  currency?: string;
  fee?: string | number | null;
  tax?: string | number | null;
  status?: ActivityStatus;
  needsReview?: boolean;
  comment?: string | null;
  /** Omit to keep the stored description; null or "" clears it. */
  description?: string | null;
  fxRate?: string | number | null;
  metadata?: string | Record<string, unknown>;
}

export interface ActivityBulkMutationRequest {
  creates?: ActivityCreate[];
  updates?: ActivityUpdate[];
  deleteIds?: string[];
}

export interface ActivityBulkMutationError {
  id?: string;
  action: string;
  message: string;
}

export interface ActivityBulkIdentifierMapping {
  tempId?: string | null;
  activityId: string;
}

export interface ActivityBulkMutationResult {
  created: Activity[];
  updated: Activity[];
  deleted: Activity[];
  createdMappings: ActivityBulkIdentifierMapping[];
  errors: ActivityBulkMutationError[];
}

interface InternalTransferPairRequestBase {
  sourceGroupId?: string;
  fromAccountId: string;
  toAccountId: string;
  activityDate: string | Date;
  sourceAmount: string | number;
  destinationAmount: string | number;
  sourceCurrency: string;
  destinationCurrency: string;
  /** @deprecated Execution-rate hint accepted for compatibility; cash amounts are authoritative.
   * Never stored in Activity.fxRate (the activity-to-account valuation override).
   * Derive the transfer rate from destinationAmount / sourceAmount instead.
   */
  fxRate?: string | number | null;
  notes?: string | null;
  transferMode?: 'cash';
}

/** Create both legs of a new internal transfer pair. */
export interface CreateInternalTransferPairRequest extends InternalTransferPairRequestBase {
  /** Stored on both legs. Change one leg's later with `activities.update`. */
  description?: string | null;
  transferOutId?: never;
  transferInId?: never;
}

/**
 * Update an existing internal transfer pair. Both leg ids are required: the host
 * rejects a request that names one leg without the other.
 */
export interface UpdateInternalTransferPairRequest extends InternalTransferPairRequestBase {
  transferOutId: string;
  transferInId: string;
}

export type InternalTransferPairRequest =
  | CreateInternalTransferPairRequest
  | UpdateInternalTransferPairRequest;

export interface InternalTransferPairResponse {
  transferOut: Activity;
  transferIn: Activity;
}

export interface TransferMatchCandidateRequest {
  activityId: string;
  windowDays?: number;
  limit?: number;
}

export interface TransferMatchCandidate {
  activity: Activity;
  matchKind: 'cash' | 'security' | 'cash_fx_conversion';
  confidence: 'high' | 'medium' | 'low';
  score: number;
  reasons: string[];
  warnings: string[];
}

export interface ActivityImport {
  id?: string;
  accountId: string;
  currency?: string;
  activityType: ActivityType;
  subtype?: string;
  date?: Date | string;
  symbol?: string;
  assetId?: string;
  amount?: number | string | null;
  quantity?: number | string | null;
  unitPrice?: number | string | null;
  fee?: number | string | null;
  tax?: number | string | null;
  fxRate?: number | string | null;
  accountName?: string;
  symbolName?: string;
  /** Resolved exchange MIC for the symbol (populated during validation) */
  exchangeMic?: string;
  /** Resolved quote currency hint (e.g., GBp) */
  quoteCcy?: string;
  /** Resolved instrument type hint (e.g., EQUITY, CRYPTO) */
  instrumentType?: string;
  /** Resolved quote mode hint (e.g., MANUAL, MARKET) */
  quoteMode?: string;
  /** Market data provider that resolved this import row, if selected. */
  providerId?: string;
  /** Provider-native symbol/code selected by search/import. */
  providerSymbol?: string;
  errors?: Record<string, string[]>;
  warnings?: Record<string, string[]>;
  duplicateOfId?: string;
  duplicateOfLineNumber?: number;
  isValid: boolean;
  lineNumber?: number;
  isDraft: boolean;
  forceImport?: boolean;
  /**
   * Whether a transfer or credit crosses the tracked-account boundary.
   * Controls flow classification; internal transfers may omit
   * `metadata.flow.is_external` because false is the default.
   */
  isExternal?: boolean;
  /**
   * Links the two rows of a conversion: ADJUSTMENT rows with subtype
   * CONVERSION_OUT and CONVERSION_IN, imported together. Other rows ignore
   * it; an import links a transfer's two legs itself.
   */
  sourceGroupId?: string;
  /** The user's own note, stored as the activity's notes. */
  comment?: string;
  /**
   * The statement's text for the row, such as a bank's transaction
   * description, stored as the activity's description. An import sets it only
   * on the activities it creates, so it never overwrites an edit. Without a
   * `sourceRecordId`, duplicate detection keys on it when present, else on
   * `comment` when the row has no `payee` either, so send the same text in
   * every import.
   */
  description?: string;
  /**
   * The other party's name as the source gives it, such as a bank's payee or
   * merchant column, up to 200 characters. Set it only when the source has it
   * on its own, apart from the description. Without a `sourceRecordId`,
   * duplicate detection keys on it together with `description`; older rows
   * can still be matched by it either way, so send it in every import or in
   * none. In accounts that use Spending, Wealthfolio uses it to find or create
   * the transaction's payee, unless a rule that sets a payee matches. Linked
   * transfers and other transactions outside spending, income and saving get
   * none, and a payee the user set or cleared by hand stays. This runs in the
   * background after the import returns, so the payee may not show yet.
   */
  payee?: string;
  /**
   * Labelled lines that make up `fee` and `tax`, such as commission and stamp
   * duty. Lines must add up to both totals or the row is rejected; they are
   * stored in the activity's `metadata.charges` and change no calculation.
   */
  charges?: ActivityCharge[];
  /**
   * Your own ID for the transaction this row records, such as a statement's
   * reference. A row with one is a duplicate of the activity your add-on
   * imported with the same ID into the same account, whatever its values or
   * comment, and is skipped like other duplicates. Keep each ID the same in
   * every import and different for every separate transaction. A row with an
   * ID also matches an activity it would match without one that was imported
   * without an ID, so sending IDs doesn't import earlier rows again. The
   * activity stores it as `addon:<your add-on id>:<ID>` in `sourceRecordId`.
   * IDs are trimmed; blank IDs are treated as absent. Matching by ID is scoped
   * to your add-on, but the values fallback can match any import without an ID
   * in the account, including CSV or another add-on's imports.
   */
  sourceRecordId?: string;
  /**
   * Details to keep with the activity, stored in its metadata under
   * `addons[<your add-on id>]`, apart from the keys Wealthfolio reads.
   */
  metadata?: Record<string, unknown>;
}

/**
 * One labelled part of an activity's fee or tax, in the activity's currency
 * (a GBp line is converted to GBP like the totals).
 */
export interface ActivityCharge {
  category: 'fee' | 'tax';
  label: string;
  amount: number | string;
}

export interface ImportActivitiesSummary {
  total: number;
  imported: number;
  skipped: number;
  duplicates: number;
  assetsCreated: number;
  success: boolean;
}

export interface ImportActivitiesResult {
  activities: ActivityImport[];
  importRunId: string;
  summary: ImportActivitiesSummary;
}

export interface ImportMappingData {
  accountId: string;
  fieldMappings: Record<string, string | string[]>;
  activityMappings: Record<string, string[]>;
  symbolMappings: Record<string, string>;
  accountMappings: Record<string, string>;
}

export interface SymbolSearchResult {
  exchange: string;
  /** Canonical exchange MIC code (e.g., "XNAS", "XTSE") */
  exchangeMic?: string;
  /** Canonical asset symbol used for persistence (e.g., "SHOP" for "SHOP.TO") */
  canonicalSymbol?: string;
  /** Canonical exchange MIC used for persistence */
  canonicalExchangeMic?: string;
  /** Market data provider that returned or resolved this symbol */
  providerId?: string;
  /** Provider-native symbol/code (e.g., Yahoo "BRK-B") */
  providerSymbol?: string;
  /** Friendly exchange name (e.g., "NASDAQ" instead of "NMS" or "XNAS") */
  exchangeName?: string;
  /** Currency derived from exchange (e.g., "USD", "CAD") */
  currency?: string;
  shortName: string;
  quoteType: string;
  symbol: string;
  index: string;
  score: number;
  typeDisplay: string;
  longName: string;
  dataSource?: string;
  /** Asset kind for custom assets (e.g., "INVESTMENT", "OTHER") */
  assetKind?: string;
  /** True if this asset already exists in user's database */
  isExisting?: boolean;
  /** The existing asset ID if found */
  existingAssetId?: string;
}

export interface MarketDataProviderInfo {
  id: string;
  name: string;
  logoFilename: string;
  lastSyncedDate: string | null;
}

export interface Tag {
  id: string;
  name: string;
  activityId: string | null;
}

export interface ImportValidationResult {
  activities: ActivityImport[];
  validationSummary: {
    totalRows: number;
    validCount: number;
    invalidCount: number;
  };
}

export type ValidationResult =
  | { status: 'success' }
  | { status: 'error'; errors: string[] };

// Holding types
export interface Instrument {
  id: string;
  symbol: string;
  name?: string | null;
  currency: string;
  notes?: string | null;
  quoteMode: QuoteMode;
  preferredProvider?: string | null;
  classifications?: AssetClassifications | null;
}

export interface AssetClassifications {
  assetType?: TaxonomyCategory | null;
  riskCategory?: TaxonomyCategory | null;
  assetClasses: CategoryWithWeight[];
  sectors: CategoryWithWeight[];
  regions: CategoryWithWeight[];
  customGroups: CategoryWithWeight[];
}

export interface TaxonomyCategory {
  id: string;
  taxonomyId: string;
  parentId?: string | null;
  name: string;
  key: string;
  color: string;
  description?: string | null;
  sortOrder: number;
  createdAt: string;
  updatedAt: string;
}

export interface CategoryRef {
  id: string;
  name: string;
}

export interface CategoryWithWeight {
  category: TaxonomyCategory;
  topLevelCategory: CategoryRef;
  weight: number;
}

/**
 * The three fixed activity-scope taxonomies a categorization rule can target,
 * in Wealthfolio's own vocabulary (matches the app's quick-categorize picker).
 */
export type SpendCategoryKind = 'expense' | 'income' | 'saving';

/**
 * A selectable spend category, flattened from one of the three activity-scope
 * taxonomies. Used to classify activities (e.g. WITHDRAWALs) via categorization
 * rules, as distinct from the asset-classification taxonomies above.
 */
export interface SpendCategory {
  kind: SpendCategoryKind;
  taxonomyId: string;
  categoryId: string;
  /** Machine key, e.g. "groceries" */
  key: string;
  /** Display name, e.g. "Groceries" */
  name: string;
  /** Full breadcrumb path, e.g. "Food & Dining / Groceries" */
  path: string;
}

export type CategorizationRuleMatchType = 'contains' | 'starts_with' | 'exact' | 'regex';

/**
 * A categorization rule as returned by the host. `getRules()` only ever
 * returns rules this addon created via `saveRule`.
 */
export interface CategorizationRule {
  id: string;
  name: string;
  pattern: string;
  matchType: CategorizationRuleMatchType;
  kind: SpendCategoryKind;
  categoryId: string;
  /** Restricted to one activity type, e.g. "WITHDRAWAL". Absent if it matches any type. */
  activityType?: ActivityType;
  /** Restricted to one account. Absent if it applies to all accounts. */
  accountId?: string;
  priority: number;
  createdAt: string;
  updatedAt: string;
}

export interface CategorizationRuleInput {
  /**
   * Stable key you choose and keep reusing for the same logical rule across
   * edits/re-saves. Internally combined with your addon's id, so it can't
   * collide with another addon's ruleKey. Calling this again with the same
   * ruleKey updates the existing rule in place instead of creating a
   * duplicate, unless the user changed it to match a payee (see `saveRule`).
   */
  ruleKey: string;
  /** Shown in Wealthfolio's own Settings → Spending → Rules UI */
  name: string;
  /**
   * Text matched against the activity's notes, its description and the payee
   * name its source gave, each on its own.
   */
  pattern: string;
  /** @default "contains" */
  matchType?: CategorizationRuleMatchType;
  kind: SpendCategoryKind;
  categoryId: string;
  /** Restrict to one activity type, e.g. "WITHDRAWAL". Omit to match any type. */
  activityType?: ActivityType;
  /** Restrict the rule to one account. Omit for a rule that applies everywhere. */
  accountId?: string;
  /** @default 0 */
  priority?: number;
}

export interface ActivityTaxonomyAssignment {
  id: string;
  activityId: string;
  taxonomyId: string;
  categoryId: string;
  weight: number;
  source: string;
  createdAt: string;
  updatedAt: string;
}

export interface ActivitySplit {
  id: string;
  activityId: string;
  taxonomyId: string;
  categoryId: string;
  amount: string | number;
  note?: string | null;
  sortOrder: number;
  createdAt: string;
  updatedAt: string;
}

export type CashFlowBucket = 'spending' | 'income' | 'saving' | 'neutral';
export type TransferLinkStatus = 'linked' | 'unlinked' | 'invalid';
export type CashActivityStatusFilter =
  | 'all'
  | 'needs_review'
  | 'no_payee'
  | 'to_review'
  | 'uncategorized'
  | 'categorized';
export type CashActivitySortField = 'date' | 'amount';
export type CashActivitySortDirection = 'asc' | 'desc';

export interface CashActivitySearchRequest {
  search?: string;
  accountIds?: string[];
  activityTypes?: ActivityType[];
  categoryIds?: string[];
  subcategoryIds?: string[];
  eventIds?: string[];
  /** Any of these payees. `"__none__"` is the transactions without one. */
  payeeIds?: string[];
  status?: CashActivityStatusFilter;
  /** Inclusive RFC3339 timestamp. */
  startDate?: string;
  /** Inclusive RFC3339 timestamp. */
  endDate?: string;
  minAmount?: number;
  maxAmount?: number;
  sortBy?: CashActivitySortField;
  sortDir?: CashActivitySortDirection;
  offset?: number;
  limit?: number;
}

/** A payee as Wealthfolio shows it. */
export interface PayeeSummary {
  id: string;
  name: string;
  brandKey?: string | null;
  /** Ticker symbol whose bundled logo is the brand's. */
  brandLogo?: string | null;
  icon?: string | null;
  color?: string | null;
}

/** A cash activity enriched with its spending classification and category assignments. */
export interface CashActivity extends Activity {
  cashFlowBucket: CashFlowBucket;
  assignments: ActivityTaxonomyAssignment[];
  splits: ActivitySplit[];
  eventId?: string | null;
  /** The payee to show; absent when there is none or it was deleted. */
  payee?: PayeeSummary | null;
  /** The name the source gave the payee. */
  importedPayee?: string | null;
  transferLinkStatus?: TransferLinkStatus | null;
  /** Signed cash movement in the activity's own currency. */
  netAmount: number;
  /** `netAmount` converted to the response's `baseCurrency`, when available. */
  netAmountBase?: number | null;
  /** Signed spending in the activity's own currency, after excluded portions are removed. */
  visibleSpendingAmount?: number;
}

export interface CurrencyNet {
  currency: string;
  amount: number;
}

export interface NetSummary {
  byCurrency: CurrencyNet[];
  converted?: CurrencyNet | null;
}

export interface CashActivitySearchResponse {
  items: CashActivity[];
  totalCount: number;
  /** Net over the complete filtered result. Present only on the first page. */
  net?: NetSummary | null;
  baseCurrency?: string | null;
}

export interface SpendingReportRequest {
  /** Inclusive RFC3339 timestamp. */
  startDate: string;
  /** Inclusive RFC3339 timestamp. */
  endDate: string;
  accountIds?: string[];
}

/** Coverage of native FX conversion attempts, not source-data completeness. */
export interface SpendingCalculationQuality {
  missingFxTransactions: number;
  missingFxCurrencies: string[];
}

export interface SpendingPeriodSummary {
  calculationQuality?: SpendingCalculationQuality;
  income: number;
  outflow: number;
  saved: number;
  /** Money brought back from savings; `net = income - outflow - saved + fromSavings`. */
  fromSavings?: number;
  net: number;
  count: number;
}

export interface SpendingCategoryBreakdownRow {
  taxonomyId: string;
  categoryId: string;
  amount: number;
  count: number;
}

export interface SpendingDayBucket {
  date: string;
  income: number;
  outflow: number;
}

export interface SpendingDayCategoryBucket {
  date: string;
  taxonomyId: string;
  categoryId: string;
  amount: number;
  count: number;
}

export interface SpendingReport {
  /** Currency of all monetary amounts; rates are taken at each period's end. */
  baseCurrency: string;
  current: SpendingPeriodSummary;
  prior: SpendingPeriodSummary;
  spendingBreakdown: SpendingCategoryBreakdownRow[];
  incomeBreakdown: SpendingCategoryBreakdownRow[];
  savingsBreakdown: SpendingCategoryBreakdownRow[];
  byDay: SpendingDayBucket[];
  byDayByCategory: SpendingDayCategoryBucket[];
}

export interface MonetaryValue {
  local: number | null;
  base: number | null;
}

export interface Lot {
  id: string;
  positionId: string;
  acquisitionDate: string;
  quantity: number;
  costBasis: number;
  acquisitionPrice: number;
  acquisitionFees: number;
}

export interface Position {
  id: string;
  accountId: string;
  assetId: string;
  quantity: number;
  averageCost: number;
  totalCostBasis: number;
  currency: string;
  inceptionDate: string;
  lots: Lot[];
}

export interface CashHolding {
  id: string;
  accountId: string;
  currency: string;
  amount: number;
  lastUpdated: string;
}

export interface Holding {
  id: string;
  holdingType: HoldingType;
  accountId: string;
  instrument?: Instrument | null;
  assetKind?: AssetKind | null;
  quantity: number;
  openDate?: string | Date | null;
  lots?: Lot[] | null;
  localCurrency: string;
  baseCurrency: string;
  fxRate?: number | null;
  marketValue: MonetaryValue;
  costBasis?: MonetaryValue | null;
  price?: number | null;
  unrealizedGain?: MonetaryValue | null;
  unrealizedGainPct?: number | null;
  realizedGain?: MonetaryValue | null;
  realizedGainPct?: number | null;
  totalGain?: MonetaryValue | null;
  totalGainPct?: number | null;
  income?: MonetaryValue | null;
  totalReturn?: MonetaryValue | null;
  totalReturnPct?: number | null;
  returnBasis?: MonetaryValue | null;
  /** Open cost with each account's long or short sign dropped before adding. */
  grossCostBasis?: MonetaryValue | null;
  /** `returnBasis` with each position's and each disposal's sign dropped: what
   * the return percentages divide by, so a short and a long do not cancel. */
  grossReturnBasis?: MonetaryValue | null;
  dayChange?: MonetaryValue | null;
  dayChangePct?: number | null;
  prevCloseValue?: MonetaryValue | null;
  weight: number | null;
  asOfDate: string;
}

/**
 * Asset interface matching the v3 backend model.
 * Identity is opaque (UUID). Classification is via `kind` and `instrumentType`.
 */
export interface Asset {
  id: string;

  // Core identity
  kind: AssetKind;
  name?: string | null;
  displayCode?: string | null; // User-visible ticker/label
  notes?: string | null;
  metadata?: Record<string, unknown>;

  // Status
  isActive?: boolean;

  // Valuation
  quoteMode: QuoteMode;
  quoteCcy: string; // Currency prices/valuations are quoted in

  // Instrument identity (null for non-market assets)
  instrumentType?: string | null; // EQUITY, CRYPTO, FX, OPTION, METAL
  instrumentSymbol?: string | null; // Canonical symbol (AAPL, BTC, EUR)
  instrumentExchangeMic?: string | null; // ISO 10383 MIC (XNAS, XTSE)

  // Computed canonical key (read-only from DB)
  instrumentKey?: string | null;

  // Provider configuration (single JSON blob)
  providerConfig?: Record<string, unknown> | null;

  // Derived
  exchangeName?: string | null; // Friendly exchange name (e.g., "NASDAQ")

  // Audit
  createdAt: string;
  updatedAt: string;
}

/**
 * Alternative asset holding with valuation details (property, vehicle,
 * collectible, precious metal, liability, other). Simplified model: no
 * account, no activities, just asset + quotes.
 */
export interface AlternativeAssetHolding {
  /** Asset ID (e.g., "PROP-a1b2c3d4") */
  id: string;
  /** Asset kind (property, vehicle, collectible, precious, liability, other) */
  kind: string;
  /** Asset name */
  name: string;
  /** Asset symbol (display type label, e.g., "Property", "Vehicle") */
  symbol: string;
  /** Currency */
  currency: string;
  /** Current market value from latest quote */
  marketValue: string;
  /** Purchase price if available (from metadata) */
  purchasePrice?: string | null;
  /** Purchase date if available (from metadata) */
  purchaseDate?: string | null;
  /** Unrealized gain (market_value - purchase_price) */
  unrealizedGain?: string | null;
  /** Unrealized gain percentage */
  unrealizedGainPct?: string | null;
  /** Date of the latest valuation (ISO format) */
  valuationDate: string;
  /** Kind-specific metadata */
  metadata?: Record<string, unknown> | null;
  /** For liabilities: linked asset ID if any */
  linkedAssetId?: string | null;
  /** Asset notes */
  notes?: string | null;
}

export interface Quote {
  id: string;
  createdAt: string;
  dataSource: string;
  timestamp: string;
  assetId: string;
  open: number;
  high: number;
  low: number;
  volume: number;
  close: number;
  adjclose: number;
  currency: string;
  notes?: string | null;
}

export interface QuoteUpdate {
  timestamp: string;
  assetId: string;
  open: number;
  high: number;
  low: number;
  volume: number;
  close: number;
  dataSource: string;
}

export interface Settings {
  /** Theme ID (palette and shape). Absent on hosts without themes. */
  themeId?: string;
  /**
   * Gain and loss colours: 'green-up', 'red-up' or 'red-up-blue-down'; synced across
   * the user's devices. Absent on older hosts, which show green up.
   */
  gainColors?: string;
  theme: string;
  font: string;
  /** Text size name (small, default, large, extra-large). Absent on hosts without it. */
  textSize?: string;
  baseCurrency: string;
  /** Return method the person chose: 'twr' time-weighted, 'irr' money-weighted; legacy 'valueReturn' reads as money-weighted. */
  defaultReturnMetric: 'twr' | 'irr' | 'valueReturn';
  /**
   * Yearly risk-free rate for the base currency, in percent with up to two decimals
   * ("6.5"); absent without one. Saving an empty string removes it.
   */
  riskFreeRatePercent?: string | null;
  timezone?: string;
  onboardingCompleted: boolean;
  autoUpdateCheckEnabled: boolean;
  menuBarVisible: boolean;
  syncEnabled: boolean;
}

export type GoalType =
  | 'retirement'
  | 'education'
  | 'wedding'
  | 'home'
  | 'car'
  | 'custom_save_up';
export type GoalLifecycle = 'active' | 'achieved' | 'archived';
export type GoalHealth = 'on_track' | 'at_risk' | 'off_track' | 'not_applicable';

export interface Goal {
  id: string;
  goalType?: GoalType;
  title: string;
  description?: string;
  targetAmount: number;
  statusLifecycle?: GoalLifecycle;
  statusHealth?: GoalHealth;
  priority?: number;
  coverImageKey?: string;
  currency?: string;
  startDate?: string;
  targetDate?: string;
  summaryCurrentValue?: number;
  summaryProgress?: number;
  projectedCompletionDate?: string;
  projectedValueAtTargetDate?: number;
  summaryTargetAmount?: number;
  createdAt?: string;
  updatedAt?: string;
  allocations?: GoalAllocation[];
}

export interface GoalAllocation {
  id: string;
  goalId: string;
  accountId: string;
  sharePercent: number;
  taxBucket?: string;
}

export interface GoalProgress {
  goalId: string;
  name: string;
  targetValue: number;
  currentValue: number;
  progress: number;
  currency: string;
  statusHealth?: GoalHealth;
  targetDate?: string;
}

export interface IncomeByAsset {
  assetId: string;
  kind: AssetKind;
  symbol: string;
  name: string;
  /** Income of every type. */
  income: number;
  /** The part of `income` that is dividends; absent on older hosts. */
  dividendIncome?: number;
}

export interface IncomeSummary {
  period: string;
  byMonth: Record<string, number>;
  byType: Record<string, number>;
  byAsset: Record<string, IncomeByAsset>;
  byCurrency: Record<string, number>;
  totalIncome: number;
  currency: string;
  monthlyAverage: number;
  yoyGrowth: number | null;
  /** Currencies with no exchange rate to `currency`, left out of the converted totals. */
  unconvertedCurrencies: string[];
}

export interface DateRange {
  from: Date | undefined;
  to: Date | undefined;
}

export type TimePeriod = '1D' | '1W' | '1M' | '3M' | '6M' | 'YTD' | '1Y' | '5Y' | 'ALL';

export type ValuationStatus = 'complete' | 'partialUnpriced' | 'unavailable';
export type BasisStatus = 'complete' | 'partialUnknown' | 'unknown' | 'notApplicable';

export interface AccountValuation {
  id: string;
  accountId: string;
  valuationDate: string;
  accountCurrency: string;
  baseCurrency: string;
  fxRateToBase: number;
  cashBalance: number;
  investmentMarketValue: number;
  totalValue: number;
  costBasis: number;
  netContribution: number;
  cashBalanceBase: number;
  investmentMarketValueBase: number;
  totalValueBase: number;
  costBasisBase: number;
  netContributionBase: number;
  externalInflowBase: number;
  externalOutflowBase: number;
  externalFlowSource:
    | 'NO_FLOW'
    | 'UNKNOWN'
    | 'CASH_AMOUNT'
    | 'QUOTE_DERIVED_MARKET_VALUE'
    | 'COST_BASIS_FALLBACK'
    | 'REMOVED_LOT_BASIS_FALLBACK'
    | 'LEGACY_ACTIVITY_AMOUNT_FALLBACK'
    | 'UNKNOWN_BOUNDARY_TRANSFER'
    | 'UNPRICED_HOLDINGS_TRANSITION'
    | 'ACTIVITY_DERIVED'
    | 'STORED_GROSS'
    | 'NET_CONTRIBUTION_FALLBACK'
    | 'MIXED'
    | 'MIXED_EXACT';
  performanceEligibleValueBase: number;
  valueStatus: ValuationStatus;
  basisStatus: BasisStatus;
  calculatedAt: string;
}

export interface AccountSummaryView {
  accountId: string;
  accountName: string;
  accountType: string;
  accountGroup: string | null;
  accountCurrency: string;
  totalValueAccountCurrency: number;
  totalValueBaseCurrency: number;
  baseCurrency: string;
  performance: SimplePerformanceResult;
}

export interface SimplePerformanceResult {
  accountId: string;
  totalValue?: number | null;
  accountCurrency?: string | null;
  baseCurrency?: string | null;
  fxRateToBase?: number | null;
  totalGainLossAmount?: number | null;
  cumulativeReturnPercent?: number | null;
  portfolioWeight?: number | null;
}

/** @deprecated Use SimplePerformanceResult. */
export type SimplePerformanceMetrics = SimplePerformanceResult;

export interface AccountGroup {
  groupName: string;
  accounts: AccountSummaryView[];
  totalValueBaseCurrency: number;
  baseCurrency: string;
  performance: SimplePerformanceResult;
  accountCount: number;
}

export interface ExchangeRate {
  id: string;
  fromCurrency: string;
  toCurrency: string;
  fromCurrencyName?: string;
  toCurrencyName?: string;
  rate: number;
  source: string;
  isLoading?: boolean;
  timestamp: string;
}

export interface ExchangeRateDateQuery {
  fromCurrency: string;
  toCurrency: string;
  /** Requested date in YYYY-MM-DD format. */
  date: string;
}

export interface ExchangeRateDateResult {
  fromCurrency: string;
  toCurrency: string;
  date: string;
  rate: number | null;
  error: string | null;
}

export interface ContributionLimit {
  id: string;
  groupName: string;
  contributionYear: number;
  limitAmount: number;
  accountIds?: string | null;
  startDate?: string | null;
  endDate?: string | null;
  isRecurring?: boolean;
  createdAt?: string;
  updatedAt?: string;
}

export type NewContributionLimit = Omit<
  ContributionLimit,
  'id' | 'createdAt' | 'updatedAt'
>;

export interface AccountDeposit {
  amount: number;
  currency: string;
  convertedAmount: number;
}

export interface DepositsCalculation {
  total: number;
  baseCurrency: string;
  byAccount: Record<string, AccountDeposit>;
}

export const ACTIVITY_TYPE_PREFIX_LENGTH = 12;

export interface ReturnData {
  date: string;
  value: number;
}

export interface PerformanceResult {
  scope: PerformanceScopeDescriptor;
  period: PerformancePeriod;
  returns: PerformanceReturns;
  attribution: PerformanceAttribution;
  risk: PerformanceRisk;
  dataQuality: PerformanceDataQuality;
  basisStatus?: BasisStatus;
  summary?: PerformanceSummary;
  isHoldingsMode?: boolean;
  isMixedTrackingMode?: boolean;
  /** What the returns are built from. */
  amounts?: PerformanceAmounts;
  /** Transfers in the period that withhold the time- and money-weighted returns. */
  unclassifiedTransfers?: PerformanceUnclassifiedTransfer[];
}

/** How the money in and out of a period is known. */
export type PerformanceFlowKnowledge = 'confirmed' | 'inferred' | 'missing';

/** The gain and capital of the accounts of one tracking mode in a mixed scope. */
export interface PerformanceAmountsPart {
  tracking: 'TRANSACTIONS' | 'HOLDINGS';
  gain: number;
  capital: number;
}

/**
 * The amounts a period's return is built from, in the scope's currency. An
 * amount that does not apply to the scope, or cannot be known, is missing.
 */
export interface PerformanceAmounts {
  /**
   * The day the amounts open on, when it is later than the period's start: an
   * account that earned income before any money was put in is measured from
   * the close before its first deposit.
   */
  startDate?: string | null;
  startValue?: number | null;
  /** Deposits and transfers in; purchases in an account that does not track cash. */
  moneyIn?: number | null;
  moneyOut?: number | null;
  gain?: number | null;
  endValue?: number | null;
  /** What an ROI divides the gain by: book cost, or a mixed scope's capital. */
  capital?: number | null;
  flows: PerformanceFlowKnowledge;
  /** A mixed scope's transactions accounts and its holdings accounts. */
  parts?: PerformanceAmountsPart[];
}

/**
 * A transfer that is neither matched to another account nor marked external;
 * it withholds the time- and money-weighted returns of its period.
 */
export interface PerformanceUnclassifiedTransfer {
  activityId: string;
  accountId: string;
  date: string;
  /** Unsigned, in `currency`; missing for a transfer of securities. */
  amount?: number | null;
  currency: string;
  outflow: boolean;
}

/** @deprecated Use PerformanceResult. */
export type PerformanceMetrics = PerformanceResult;

export interface PerformanceScopeDescriptor {
  id: string;
  currency: string;
}

export interface PerformancePeriod {
  startDate?: string | null;
  endDate?: string | null;
}

export type PerformanceSummaryBasis =
  | 'marketValue'
  | 'bookBasis'
  | 'mixed'
  | 'notApplicable';
export type PerformanceSummaryStatus = 'complete' | 'unavailable';

export interface PerformanceSummary {
  amount?: number | null;
  basis: PerformanceSummaryBasis;
  quality: PerformanceDataQuality['status'];
  amountStatus: PerformanceSummaryStatus;
  basisStatus: BasisStatus;
  reasons: string[];
}

/** One way of measuring return; `period` is missing when the scope cannot support it. */
export interface PerformanceReturnView {
  period?: number | null;
  /** Yearly rate: the same return over a year, from one year of history. ROI has none. */
  annualized?: number | null;
  /** Cumulative curve, filled by `calculateHistory` only. */
  series?: ReturnData[];
  /** Why `period` is missing. */
  unavailableReason?: string | null;
  /** Stable code of `unavailableReason` (e.g. `MIXED_TWR_NOT_APPLICABLE`). */
  unavailableReasonCode?: string | null;
}

export interface PerformanceReturns {
  /** Time-weighted: deposits and withdrawals do not move it. */
  twr: PerformanceReturnView;
  /** Money-weighted: the internal rate of return on the dated deposits and withdrawals. */
  moneyWeighted: PerformanceReturnView;
  /** ROI, gain over the capital put in: holdings accounts over their full history, and mixed scopes. */
  returnOnCost: PerformanceReturnView;
}

export interface PerformanceAttribution {
  contributions: number;
  distributions: number;
  income: number;
  realizedPnl: number;
  unrealizedPnlChange: number;
  fxEffect: number;
  fees: number;
  taxes: number;
  residual: number;
}

/** Why a risk ratio is missing. */
export type RiskRatioNote =
  | 'UNDER_A_YEAR'
  | 'INCOMPLETE_HISTORY'
  | 'NO_DRAWDOWN'
  | 'NO_VOLATILITY'
  | 'NO_LOSSES'
  | 'TOTAL_LOSS'
  /** The risk-free rate is set for the base currency, and the line is in another. */
  | 'OTHER_CURRENCY'
  /** Sortino with a nonzero risk-free rate: no return fell below its share of it. */
  | 'NONE_BELOW_RISK_FREE';

export interface PerformanceRisk {
  volatility?: number | null;
  maxDrawdown?: number | null;
  peakDate?: string | null;
  troughDate?: string | null;
  recoveryDate?: string | null;
  drawdownDurationDays?: number | null;
  /** Yearly time-weighted return over the max drawdown; from one year of history. */
  calmarRatio?: number | null;
  /** Yearly time-weighted return less the risk-free rate, over volatility. */
  sharpeRatio?: number | null;
  /** Yearly time-weighted return less the risk-free rate, over the downside deviation below each period's share of it. */
  sortinoRatio?: number | null;
  /** Yearly risk-free rate set for the base currency when the risk figures were read (0.065 for 6.5%); missing without one. Sharpe and Sortino use it for a line in the base currency. */
  riskFreeRate?: number | null;
  /** Why each ratio is missing, when the risk figures were computed. */
  calmarUnavailableReason?: RiskRatioNote | null;
  sharpeUnavailableReason?: RiskRatioNote | null;
  sortinoUnavailableReason?: RiskRatioNote | null;
  /** Number of returns the risk figures are computed from. */
  periodCount?: number | null;
}

export interface PerformanceDataQuality {
  status: 'ok' | 'partial' | 'noData' | 'notApplicable';
  warnings?: string[];
  notApplicableReasons?: string[];
}

export interface UpdateAssetProfile {
  id: string;
  displayCode?: string | null;
  name?: string | null;
  notes?: string | null;
  kind?: AssetKind | null;
  quoteMode?: QuoteMode | null;
  providerConfig?: Record<string, unknown> | null;
}

export interface TrackedItem {
  id: string;
  type: 'account' | 'symbol';
  name: string;
}

// ============================================================================
// Import Run Types
// ============================================================================

export type ImportRunType = 'SYNC' | 'IMPORT';
export type ImportRunMode = 'INITIAL' | 'INCREMENTAL' | 'BACKFILL' | 'REPAIR';
export type ImportRunStatus =
  | 'RUNNING'
  | 'APPLIED'
  | 'NEEDS_REVIEW'
  | 'FAILED'
  | 'CANCELLED';
export type ReviewMode = 'NEVER' | 'ALWAYS' | 'IF_WARNINGS';

export interface ImportRunSummary {
  fetched: number;
  inserted: number;
  updated: number;
  skipped: number;
  warnings: number;
  errors: number;
  removed: number;
}

export interface ImportRun {
  id: string;
  accountId: string;
  sourceSystem: string;
  runType: ImportRunType;
  mode: ImportRunMode;
  status: ImportRunStatus;
  startedAt: string;
  finishedAt?: string;
  reviewMode: ReviewMode;
  appliedAt?: string;
  checkpointIn?: Record<string, unknown>;
  checkpointOut?: Record<string, unknown>;
  summary?: ImportRunSummary;
  warnings?: string[];
  error?: string;
  createdAt: string;
  updatedAt: string;
}

// ============================================================================
// Sync State Types
// ============================================================================

export type SyncStatus = 'IDLE' | 'RUNNING' | 'NEEDS_REVIEW' | 'FAILED';

export interface BrokerSyncState {
  accountId: string;
  provider: string;
  checkpointJson?: Record<string, unknown>;
  lastAttemptedAt?: string;
  lastSuccessfulAt?: string;
  lastError?: string;
  lastRunId?: string;
  syncStatus: SyncStatus;
  createdAt: string;
  updatedAt: string;
}

// ============================================================================
// Snapshot Types
// ============================================================================

export interface SnapshotInfo {
  id: string;
  snapshotDate: string;
  source: string;
  positionCount: number;
  cashCurrencyCount: number;
}

export interface SnapshotHoldingInput {
  assetId?: string;
  symbol: string;
  quantity: string;
  currency: string;
  averageCost?: string;
  exchangeMic?: string;
  quoteCcy?: string;
  instrumentType?: string;
  providerId?: string;
  providerSymbol?: string;
  name?: string;
  dataSource?: string;
  assetKind?: string;
}

export interface SnapshotPositionInput {
  symbol: string;
  quantity: string;
  avgCost?: string;
  currency: string;
  exchangeMic?: string;
  quoteCcy?: string;
  instrumentType?: string;
  providerId?: string;
  providerSymbol?: string;
}

export interface SnapshotInput {
  date: string;
  positions: SnapshotPositionInput[];
  cashBalances: Record<string, string>;
}

export interface SnapshotSymbolCheckResult {
  symbol: string;
  found: boolean;
  assetName?: string;
  assetId?: string;
  currency?: string;
  exchangeMic?: string;
}

export interface CheckSnapshotImportResult {
  existingDates: string[];
  symbols: SnapshotSymbolCheckResult[];
  validationErrors: string[];
}

export interface SnapshotImportResult {
  snapshotsImported: number;
  snapshotsFailed: number;
  errors: string[];
}

// Spending budget and event configuration shared by the public host API.
export type BudgetTargetType = 'category' | 'group_buffer';
export type BudgetRolloverTargetType = 'category' | 'group';

export interface BudgetGroup {
  id: string;
  name: string;
  key: string;
  color: string | null;
  icon: string | null;
  sortOrder: number;
  isSystem: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface NewBudgetGroup {
  id?: string;
  name: string;
  key?: string;
  color?: string | null;
  icon?: string | null;
  sortOrder?: number;
  isSystem?: boolean;
}

export interface UpdateBudgetGroup {
  name?: string;
  color?: string | null;
  icon?: string | null;
  sortOrder?: number;
}

export interface BudgetGroupAssignment {
  id: string;
  groupId: string;
  taxonomyId: string;
  categoryId: string;
  createdAt: string;
  updatedAt: string;
}

export interface BudgetTarget {
  id: string;
  periodKey: string;
  targetType: BudgetTargetType;
  taxonomyId: string | null;
  categoryId: string | null;
  groupId: string | null;
  amount: string;
  createdAt: string;
  updatedAt: string;
}

export interface NewBudgetTarget {
  id?: string;
  periodKey: string;
  targetType: BudgetTargetType;
  taxonomyId?: string | null;
  categoryId?: string | null;
  groupId?: string | null;
  amount: string;
}

/** One target for `budgets.setTargets`; upserted by its category or group. */
export type BudgetTargetInput =
  | {
      targetType: 'category';
      categoryId: string;
      /** Defaults to the spending taxonomy (`spending_categories`). */
      taxonomyId?: string;
      amount: number | string;
    }
  | {
      targetType: 'group_buffer';
      groupId: string;
      amount: number | string;
    };

export interface BudgetRolloverSetting {
  id: string;
  targetType: BudgetRolloverTargetType;
  taxonomyId: string | null;
  categoryId: string | null;
  groupId: string | null;
  enabled: boolean;
  startMonth: string;
  startingBalance: string;
  createdAt: string;
  updatedAt: string;
}

export interface NewBudgetRolloverSetting {
  id?: string;
  targetType: BudgetRolloverTargetType;
  taxonomyId?: string | null;
  categoryId?: string | null;
  groupId?: string | null;
  enabled?: boolean;
  startMonth: string;
  startingBalance: string;
}

export interface BudgetCategoryRow {
  taxonomyId: string;
  categoryId: string;
  groupId: string | null;
  parentId: string | null;
  name: string;
  color: string | null;
  icon: string | null;
  target: number;
  actual: number;
  rolloverIn: number;
  rolloverOut: number;
  remaining: number;
  overspent: boolean;
  hasDefaultTarget: boolean;
  hasMonthOverride: boolean;
  rolloverEnabled: boolean;
}

export interface BudgetGroupRow {
  group: BudgetGroup;
  categoryTargetTotal: number;
  buffer: number;
  plannedTotal: number;
  actual: number;
  rolloverIn: number;
  rolloverOut: number;
  remaining: number;
  overspent: boolean;
  rolloverEnabled: boolean;
  /** Savings categories listed in the group: a goal, outside the figures above. */
  savingsTargetTotal: number;
  savingsActual: number;
  categories: BudgetCategoryRow[];
}

/**
 * `spending*` is consumption (expense categories and group buffers), a limit.
 * `savings*` is the savings goal and the money moved to savings. The plan's total
 * allocation, to compare with income, is `spendingPlanned + savingsPlanned`.
 */
export interface BudgetTotals {
  spendingPlanned: number;
  spendingActual: number;
  spendingRemaining: number;
  savingsPlanned: number;
  savingsActual: number;
  incomePlanned: number;
  incomeActual: number;
  groupBuffer: number;
  rolloverIn: number;
  rolloverOut: number;
  overspentCount: number;
}

export interface BudgetSnapshot {
  state: {
    groups: BudgetGroup[];
    groupAssignments: BudgetGroupAssignment[];
    targets: BudgetTarget[];
    rolloverSettings: BudgetRolloverSetting[];
  };
  computed: {
    /** Includes conversions for historical months needed by rollovers. */
    calculationQuality?: SpendingCalculationQuality;
    currency: string;
    periodKey: string;
    fxAsOf: string | null;
    groupRows: BudgetGroupRow[];
    ungroupedRows: BudgetCategoryRow[];
    incomeRows: BudgetCategoryRow[];
    totals: BudgetTotals;
  };
}

export interface EventType {
  id: string;
  /** Stable slug for seeded types (Travel, Wedding, ...). User-created types
   *  have this `null`. UIs can use it as an i18n lookup key. */
  key?: string | null;
  name: string;
  color?: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface NewEventType {
  id?: string | null;
  name: string;
  color?: string | null;
}

export interface SpendingEvent {
  id: string;
  name: string;
  description?: string | null;
  eventTypeId: string;
  startDate: string;
  endDate: string;
  createdAt: string;
  updatedAt: string;
}

export interface NewSpendingEvent {
  id?: string | null;
  name: string;
  description?: string | null;
  eventTypeId: string;
  startDate: string;
  endDate: string;
}

export interface UpdateSpendingEvent {
  name?: string;
  description?: string | null;
  eventTypeId?: string;
  startDate?: string;
  endDate?: string;
}

/** Event joined with its EventType.name for UI display. */
export interface EventWithTypeName extends SpendingEvent {
  eventTypeName: string;
}

export interface EventCategorySpending {
  categoryId: string | null;
  categoryName: string;
  color: string | null;
  amount: number;
  transactionCount: number;
}

export interface EventSpendingSummary {
  calculationQuality?: SpendingCalculationQuality;
  eventId: string;
  eventName: string;
  eventTypeId: string;
  eventTypeName: string;
  eventTypeColor: string | null;
  startDate: string;
  endDate: string;
  totalSpending: number;
  transactionCount: number;
  currency: string;
  byCategory: Record<string, EventCategorySpending>;
  dailySpending: Record<string, number>;
}

export interface EventSummariesRequest {
  startDate?: string | null;
  endDate?: string | null;
  currency?: string | null;
}

export interface SpendingContext {
  enabled: boolean;
  accountIds: string[];
  excludedCategoryIds: string[];
}

// Allocation targets shared by the public host API. Read-only; targets are
// created and edited only in the Wealthfolio UI. Weights and drift are in
// basis points (10000 = 100%).
export type AllocationTargetScopeType = 'all' | 'portfolio' | 'account';
export type AllocationBandType = 'absolute' | 'hybrid';
export type AllocationDriftStatus =
  | 'in_band'
  | 'underweight'
  | 'overweight'
  | 'not_targeted';

export interface AllocationTargetWeight {
  /** Category id within the target's taxonomy. */
  categoryId: string;
  /** The category's stable key, e.g. `REAL_ESTATE`; ids differ between installs. */
  categoryKey: string;
  categoryName: string;
  targetBps: number;
}

export interface AllocationTarget {
  id: string;
  name: string;
  scopeType: AllocationTargetScopeType;
  /** Account id or portfolio id; null when `scopeType` is `'all'`. */
  scopeId: string | null;
  /** Taxonomy the weights' categories belong to, e.g. `asset_classes`. */
  taxonomyId: string;
  /** Absolute range in bps; for `'hybrid'` bands, the floor of the range. */
  driftBandBps: number;
  bandType: AllocationBandType;
  /** Relative part of a hybrid range, in bps of the category's target. */
  relativeFactorBps: number;
  allowSells: boolean;
  wholeSharesOnly: boolean;
  /** Decimal string in the base currency. */
  minTradeAmount: string;
  maxTurnoverBps: number | null;
  weights: AllocationTargetWeight[];
  createdAt: string;
  updatedAt: string;
}

export interface AllocationDriftRow {
  categoryId: string;
  categoryName: string;
  currentBps: number;
  targetBps: number;
  driftBps: number;
  currentValue: number;
  targetValue: number;
  valueDelta: number;
  /** Range applied to this category after resolving a hybrid band. */
  effectiveBandBps: number;
  status: AllocationDriftStatus;
  isCash: boolean;
}

export interface AllocationDrift {
  targetId: string;
  scopeType: AllocationTargetScopeType;
  scopeId: string | null;
  baseCurrency: string;
  totalValue: number;
  maxDriftBps: number;
  outOfBandCount: number;
  deployableCash: number;
  rows: AllocationDriftRow[];
}
