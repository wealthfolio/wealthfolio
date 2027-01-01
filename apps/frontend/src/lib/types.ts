import {
  activityChargeSchema,
  importActivitySchema,
  importMappingSchema,
  parseConfigSchema,
} from "@/lib/schemas";
import * as z from "zod";
import type { LoanSetup } from "@/adapters/shared/alternative-assets";
import {
  AccountType,
  ACTIVITY_TYPE_DISPLAY_NAMES,
  ActivityStatus,
  ActivityType,
  AssetKind,
  type ExportDataType,
  HoldingType,
  QuoteMode,
  SUBTYPE_DISPLAY_NAMES,
} from "./constants";
export { ImportType } from "@/lib/schemas";

export {
  accountCapabilities,
  AccountPurpose,
  accountPurposeAccountTypes,
  accountSupportsPurpose,
  AccountType,
  ACTIVITY_SUBTYPES,
  ACTIVITY_TYPE_DISPLAY_NAMES,
  ACTIVITY_TYPES,
  ActivityStatus,
  ActivityType,
  ALTERNATIVE_ASSET_DEFAULT_GROUPS,
  ALTERNATIVE_ASSET_KIND_DISPLAY_NAMES,
  AlternativeAssetKind,
  ASSET_KIND_DISPLAY_NAMES,
  AssetKind,
  createPortfolioAccount,
  DataSource,
  defaultGroupForAccountType,
  ExportDataType,
  ExportedFileFormat,
  HOLDING_CATEGORY_FILTERS,
  HOLDING_GROUP_DISPLAY_NAMES,
  HOLDING_GROUP_ORDER,
  HoldingType,
  ImportFormat,
  isLiabilityAccountType,
  isReportAccountType,
  PricingMode,
  QuoteMode,
  REPORT_ACCOUNT_TYPES,
  SUBTYPE_DISPLAY_NAMES,
} from "./constants";

export type { HoldingCategoryFilterId } from "./constants";

export type { ActivitySubtype } from "./constants";

export type { ExportTarget } from "./constants";

/** Export screen choices; each dataset uses only the options that apply to it. */
export interface ExportOptions {
  includeArchived: boolean;
  /** ISO date (YYYY-MM-DD) of the first dated row to include. */
  startDate?: string;
  /** ISO date of the last dated row to include. */
  endDate?: string;
}

export type ExportDatasetGroup =
  | "accounts"
  | "investments"
  | "net-worth"
  | "spending"
  | "planning"
  | "organization";

export interface ExportDatasetSummary {
  dataset: ExportDataType;
  group: ExportDatasetGroup;
  /** Rows the file would hold; null for daily histories and holdings. */
  count: number | null;
  available: boolean;
}

export interface PortfolioWithAccounts {
  id: string;
  name: string;
  description?: string;
  sortOrder: number;
  accountIds: string[];
  createdAt: string;
  updatedAt: string;
}

export interface NewPortfolio {
  name: string;
  description?: string;
  sortOrder?: number;
  accountIds: string[];
}

export type AccountScope =
  | { type: "all" }
  | { type: "account"; accountId: string }
  | { type: "portfolio"; portfolioId: string }
  | { type: "accounts"; accountIds: string[] };

export interface Account {
  id: string;
  name: string;
  accountType: AccountType;
  group?: string; // Optional
  currency: string;
  isDefault: boolean;
  isActive: boolean;
  isArchived: boolean;
  trackingMode: TrackingMode;
  createdAt: Date;
  updatedAt: Date;
  platformId?: string; // Optional - links to platform/broker
  accountNumber?: string; // Optional - account number from broker
  meta?: string; // Optional - additional metadata as JSON string
  provider?: string; // Optional - sync provider (e.g., 'SNAPTRADE', 'PLAID', 'MANUAL')
  providerAccountId?: string; // Optional - account ID in the provider's system
}

/**
 * Activity interface matching the new backend model
 * @deprecated Use the new Activity interface with activityType field
 */
export interface ActivityLegacy {
  id: string;
  type: ActivityType;
  date: Date | string;
  quantity: number;
  unitPrice: number;
  currency: string;
  fee: number;
  tax?: number;
  isDraft: boolean;
  comment?: string | null;
  accountId?: string | null;
  createdAt: Date | string;
  symbolProfileId: string;
  updatedAt: Date | string;
  quoteMode?: QuoteMode;
}

/**
 * Activity interface matching the new backend model
 */
export interface Activity {
  // Identity
  id: string;
  accountId: string;
  assetId?: string; // NOW OPTIONAL for pure cash events

  // Classification
  activityType: string; // Canonical type (closed set of 15)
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
  /** The source's statement text, which the user can edit; `notes` is their own note. */
  description?: string | null;
  metadata?: Record<string, unknown>;

  /**
   * Optional spending event tag — sourced from the `activity_events` join
   * table and surfaced on `CashActivity` (the spending
   * search response). Plain `getActivities()` lists don't populate this
   * field; consumers that need the tag should go through the spending
   * cash-activity search, which JOINs against `activity_events`.
   */
  eventId?: string | null;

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

interface TypedActivity {
  activityType: string;
  activityTypeOverride?: string | null;
}

/**
 * What Rust's `str::trim` strips (Unicode White_Space), at either end. The
 * backend reads a blank override with that set; JavaScript's `trim()`
 * differs (it strips U+FEFF and keeps U+0085).
 */
const OVERRIDE_PADDING =
  /^[\t\n\v\f\r \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+|[\t\n\v\f\r \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+$/g;

/**
 * The user's type override, when it is not blank: a blank override is none,
 * as the backend and the portfolio engine read it.
 */
function typeOverride(activity: TypedActivity): string | undefined {
  return activity.activityTypeOverride?.replace(OVERRIDE_PADDING, "") || undefined;
}

/**
 * Helper to get effective type (respects user override)
 */
export function getEffectiveType(activity: TypedActivity): string {
  return typeOverride(activity) ?? activity.activityType;
}

/**
 * Check if activity has user override
 */
export function hasUserOverride(activity: TypedActivity): boolean {
  return typeOverride(activity) !== undefined;
}

/**
 * Get display name for an activity
 */
export function getActivityDisplayName(activity: Activity): string {
  // Check subtype first (most specific)
  if (activity.subtype && SUBTYPE_DISPLAY_NAMES[activity.subtype]) {
    return SUBTYPE_DISPLAY_NAMES[activity.subtype];
  }
  // Use effective type (respects user override)
  const effectiveType = getEffectiveType(activity);
  return (ACTIVITY_TYPE_DISPLAY_NAMES as Record<string, string>)[effectiveType] || effectiveType;
}

export interface ActivityDetails {
  id: string;
  activityType: ActivityType;
  subtype?: string | null;
  status?: ActivityStatus;
  /**
   * RFC 3339 timestamp in UTC, e.g. `2026-11-30T00:00:00+00:00`. Rows made in
   * the app use `toISOString()`, so compare instants, not the text.
   */
  date: string;
  /** Original timestamp when a cash row is adapted for editing. */
  activityDate?: string;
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
  /** Currency the asset is quoted in, which can differ from the activity currency. */
  assetQuoteCcy?: string | null;
  /** Canonical exchange MIC code for asset identification */
  exchangeMic?: string;
  instrumentType?: string;
  /** Effective multiplier owned by the resolved asset. */
  assetContractMultiplier?: string | null;
  // Sync/source metadata
  sourceSystem?: string;
  sourceRecordId?: string;
  sourceGroupId?: string;
  idempotencyKey?: string;
  importRunId?: string;
  isUserModified?: boolean;
  metadata?: Record<string, unknown>;
  transferOutId?: string;
  transferInId?: string;
  counterpartActivityId?: string;
  counterpartAccountId?: string;
  counterpartAmount?: string | null;
  counterpartCurrency?: string | null;
  counterpartFxRate?: string | null;
  /** A conversion's other row: its asset and units (see conversion-counterpart). */
  counterpartAssetId?: string | null;
  counterpartAssetSymbol?: string | null;
  counterpartQuantity?: string | null;
  counterpartDate?: string | null;
  subRows?: ActivityDetails[];
  /**
   * The account's cash in `cashBalanceCurrency`, as `cashBalanceScope` says:
   * only when the search asked for balances and the account's holdings come
   * from its activities.
   */
  cashBalance?: string | null;
  cashBalanceCurrency?: string | null;
  cashBalanceScope?: CashBalanceScope | null;
}

/**
 * What a row's `cashBalance` measures: the cash after the row (`ROW`, cash and
 * credit-card accounts), or at the end of the row's day in the account
 * currency (`DAY`, every posted row of that day carries it).
 */
export type CashBalanceScope = "ROW" | "DAY";

export interface ActivitySearchResponse {
  data: ActivityDetails[];
  meta: {
    totalRowCount: number;
  };
}

/**
 * Input used by the backend to resolve an activity asset before persistence.
 */
export interface AssetResolutionInput {
  id?: string; // Existing asset ID
  symbol?: string; // e.g., "AAPL" or undefined for cash
  exchangeMic?: string; // e.g., "XNAS" or undefined
  kind?: string; // e.g., "INVESTMENT", "OTHER" - asset kind hint
  name?: string; // Asset name hint for custom assets
  quoteMode?: QuoteMode;
  quoteCcy?: string; // Optional quote currency hint from search/provider (e.g., "GBp")
  instrumentType?: string; // Optional instrument type hint (e.g., "EQUITY", "CRYPTO")
  providerId?: string;
  providerSymbol?: string;
}

/** @deprecated Use AssetResolutionInput. */
export type SymbolInput = AssetResolutionInput;

export interface ActivityCreate {
  id?: string;
  idempotencyKey?: string;
  accountId: string;
  activityType: string;
  subtype?: string | null; // Semantic variation (DRIP, STAKING_REWARD, etc.)
  activityDate: string | Date;
  /** Optional grouping key (links paired transfer legs). */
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
  /** The statement's text. */
  description?: string | null;
  /** The other party's name as the source gives it. */
  payee?: string | null;
  fxRate?: string | number | null;
  metadata?: string | Record<string, unknown>; // Metadata (serialized to JSON string before sending)
}

/**
 * Payload for updating an EXISTING activity.
 */
export interface ActivitySplitEffect {
  activityId: string;
  removedSplits: number;
  hasRetainedCategoryAssignment: boolean;
  fingerprint: string;
}

export interface ActivityUpdate {
  unlinkTransferPairId?: string;
  /** The link group the editor saw; the unlink is refused if the pair no longer has it. */
  unlinkTransferGroupId?: string;
  /** The user chose `activityType` as the row's new type ("Change type"). */
  retype?: boolean;
  splitReview?: ActivitySplitEffect[];
  id: string;
  accountId: string;
  activityType: string;
  subtype?: string | null;
  activityDate: string | Date;
  /** Optional grouping key (links paired transfer legs). */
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
  metadata?: string | Record<string, unknown>; // Metadata (serialized to JSON string before sending)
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

export interface InternalTransferPairRequest {
  splitReview?: ActivitySplitEffect[];
  editedActivityId?: string;
  transferOutId?: string;
  transferInId?: string;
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
  /** Set on both legs of a new pair; an edit changes `editedActivityId` only. */
  description?: string | null;
  transferMode?: "cash";
}

/** Exactly one of `counterpartActivityId` or `counterpartAccountId` names the other side. */
export interface ConvertToTransferRequest {
  activityId: string;
  counterpartActivityId?: string;
  counterpartAccountId?: string;
  /** Required when the other account's currency differs from the activity's. */
  counterpartAmount?: string | number;
  splitReview?: ActivitySplitEffect[];
}

export interface InternalTransferPairResponse {
  transferOut: Activity;
  transferIn: Activity;
}

export interface TransferMatchCandidateRequest {
  activityId: string;
  windowDays?: number;
  limit?: number;
  /** For an unlinked cash transfer, also suggest the opposite deposit or withdrawal. */
  includeCashFlows?: boolean;
}

export type TransferMatchReason =
  | "same_asset"
  | "same_quantity"
  | "same_amount"
  | "same_currency"
  | "same_date"
  | "same_time"
  | "same_account"
  | "cash_fx_conversion";

export type TransferMatchWarning =
  | { code: "dates_differ"; days: number }
  | { code: "currencies_differ"; source: string; candidate: string }
  | { code: "prices_differ" }
  | { code: "another_match" };

export interface TransferMatchCandidate {
  activity: Activity;
  matchKind: "cash" | "security" | "cash_fx_conversion";
  /** "high" only for a certain match, which the core decides. */
  confidence: "high" | "medium" | "low";
  score: number;
  reasons: string[];
  warnings: string[];
  /** `reasons` as codes to translate, in the same order. */
  reasonCodes?: TransferMatchReason[];
  /** `warnings` as codes to translate, in the same order. */
  warningCodes?: TransferMatchWarning[];
}

export type TransferLinkState =
  | "linked"
  | "linked_but_marked_external"
  | "external"
  | "needs_counterpart"
  | "broken_link";

/** A posted transfer with no linked other side, and its best candidates. */
export interface UnlinkedTransfer {
  activity: Activity;
  linkState: TransferLinkState;
  candidates: TransferMatchCandidate[];
}

/** The Match transfers review, newest first. */
export interface TransferMatchReview {
  /** Pairs certain enough to link together; the only candidate is the other side. */
  certain: UnlinkedTransfer[];
  /** The rest, each with its best candidates (possibly none). */
  needsReview: UnlinkedTransfer[];
}

export interface TransferPairLinkRequest {
  activityAId: string;
  activityBId: string;
}

export interface LinkTransferPairsResult {
  linked: { transferInId: string; transferOutId: string }[];
  errors: { index: number; message: string }[];
}
export type ActivityImport = z.infer<typeof importActivitySchema>;
export type ActivityCharge = z.infer<typeof activityChargeSchema>;
export type ImportMappingData = z.infer<typeof importMappingSchema>;
export type ParseConfig = z.infer<typeof parseConfigSchema>;
export type ImportTemplateScope = "SYSTEM" | "USER";

export interface ImportTemplateData {
  id: string;
  name: string;
  scope: ImportTemplateScope;
  kind: TemplateKind;
  fieldMappings: Record<string, string | string[]>;
  activityMappings: Record<string, string[]>;
  symbolMappings: Record<string, string>;
  accountMappings: Record<string, string>;
  symbolMappingMeta: Record<
    string,
    {
      exchangeMic?: string;
      symbolName?: string;
      quoteCcy?: string;
      instrumentType?: string;
      quoteMode?: QuoteMode;
      providerId?: string;
      providerSymbol?: string;
    }
  >;
  parseConfig?: ParseConfig;
}

export type TemplateKind = "CSV_ACTIVITY" | "CSV_HOLDINGS" | "BROKER_ACTIVITY";
export type TemplateContextKind = TemplateKind;

export type BrokerProfileScope = "ACCOUNT" | "BROKER";

export interface BrokerSyncProfileData {
  id: string;
  name: string;
  scope: ImportTemplateScope;
  sourceSystem: string;
  activityMappings: Record<string, string[]>;
  symbolMappings: Record<string, string>;
  symbolMappingMeta: Record<
    string,
    {
      exchangeMic?: string;
      symbolName?: string;
      quoteCcy?: string;
      instrumentType?: string;
      providerId?: string;
      providerSymbol?: string;
    }
  >;
}

export interface SaveBrokerSyncProfileRulesRequest {
  accountId: string;
  sourceSystem: string;
  scope: BrokerProfileScope;
  activityRulePatches: Record<string, string[]>;
  securityRulePatches: Record<string, string>;
  securityRuleMetaPatches: Record<
    string,
    {
      exchangeMic?: string;
      symbolName?: string;
      quoteCcy?: string;
      instrumentType?: string;
      providerId?: string;
      providerSymbol?: string;
    }
  >;
}

// Define a generic type for the parsed row data
export type CsvRowData = Record<string, string> & { lineNumber: string };
export interface CsvRowError {
  /** Type of error that occurred */
  type: string;
  /** Standardized error code */
  code: string;
  /** Human-readable error message */
  message: string;
  /** Row index where the error occurred (optional) */
  row?: number;
  /** Column/field index where the error occurred (optional) */
  index?: number;
}

/**
 * Error encountered during CSV parsing.
 */
export interface ParseError {
  /** Row index where the error occurred (if applicable) */
  rowIndex?: number;
  /** Column index where the error occurred (if applicable) */
  columnIndex?: number;
  /** Human-readable error message */
  message: string;
  /** Error type: "parse", "encoding", "structure" */
  errorType: string;
}

/**
 * Result of parsing a CSV file.
 */
export interface ParsedStatement {
  /** Headers extracted from the CSV */
  headers: string[];
  /** Data rows (each row is an array of string values) */
  rows: string[][];
  /** The configuration values actually used (with auto-detected values filled in) */
  detectedConfig: ParseConfig;
  /** Any errors encountered during parsing */
  errors: ParseError[];
  /** Total number of data rows (excluding headers and skipped rows) */
  rowCount: number;
  /** Built-in importers (by id) that recognize the file. */
  detectedImporters?: string[];
  /**
   * Set when the file is a typed statement rather than a CSV; the headers and
   * rows are then a read-only view of its records.
   */
  format?: StatementFormat;
  /** Another export from a built-in importer's source, which it doesn't read. */
  unsupportedStatement?: UnsupportedStatement;
  /** A typed statement's accounts in file order; absent for a table. */
  statementAccounts?: StatementAccount[];
}

/** A file from a built-in importer's source that the importer doesn't read. */
export interface UnsupportedStatement {
  /** The importer's id. */
  importer: string;
  /** What the file is, such as `schwabEquityAwards`. */
  kind: string;
}

/** An account a typed statement holds transactions for. */
export interface StatementAccount {
  /** The account number as the statement writes it. */
  reference: string;
  transactionCount: number;
}

/** Typed statement formats the parse call can report. */
export type StatementFormat = "ofx";

/** A template's mapping as the statement interpreter reads it. */
export interface StatementMapping {
  fieldMappings: Record<string, string | string[] | undefined>;
  activityMappings: Record<string, string[] | undefined>;
  symbolMappings: Record<string, string | undefined>;
  symbolMappingMeta?: Record<
    string,
    | {
        exchangeMic?: string;
        symbolName?: string;
        quoteCcy?: string;
        instrumentType?: string;
        quoteMode?: string;
        providerId?: string;
        providerSymbol?: string;
      }
    | undefined
  >;
  /** Rows the user left out in the mapping step. */
  skippedRowIndexes?: readonly number[];
  /** Transaction-only profiles leave the asset columns unread. */
  ignoreAssetFields?: boolean;
}

/** How to read a statement file; the file itself is sent alongside. */
export interface InterpretStatementRequest {
  parseConfig: ParseConfig;
  mapping: StatementMapping;
  /** The user's IANA timezone; dates without a zone are placed in it. */
  timezone?: string;
  /** A built-in importer to read the file with, instead of the mapping. */
  importer?: string;
}

/** One row as the statement interpreter read it. Numbers are decimal strings. */
export interface InterpretedActivity {
  sourceRow: number;
  lineNumber: number | null;
  /** An ISO 8601 UTC instant, or the date cell as written when unread. */
  date: string;
  activityType: string | null;
  subtype: string | null;
  symbol: string | null;
  symbolName: string | null;
  isin: string | null;
  instrumentType: string | null;
  exchangeMic: string | null;
  quoteCcy: string | null;
  quoteMode: string | null;
  providerId: string | null;
  providerSymbol: string | null;
  quantity: string | null;
  unitPrice: string | null;
  amount: string | null;
  fee: string | null;
  tax: string | null;
  fxRate: string | null;
  /** The row's currency; null when the file gives none. */
  currency: string | null;
  /** The statement's account reference, as written. */
  accountId: string | null;
  /** The statement's text, as the file gives it; "" when its column is blank. */
  description: string | null;
  /** The payee's name, as the file gives it; "" when its column is blank. */
  payee: string | null;
  comment: string | null;
  isExternal: boolean | null;
  /** The file's own id for the row, scoped to its account; null when it has none. */
  sourceRecordId: string | null;
}

export type StatementDiagnostic =
  | {
      kind: "skipped";
      sourceRow: number;
      reason:
        | "mappedToSkip"
        | "skippedByUser"
        | "cancelsOut"
        | "combinedIntoSplit"
        | "pending"
        | "cancelled"
        | "summaryRow";
    }
  | { kind: "unknownType"; sourceRow: number; raw: string }
  | { kind: "unsupportedInput" }
  | { kind: "invalidNumber"; sourceRow: number; field: string }
  /** A record that corrects or deletes an earlier one; it is not applied. */
  | { kind: "correction"; sourceRow: number; action: string; correctedId: string };

export interface InterpretedStatement {
  activities: InterpretedActivity[];
  diagnostics: StatementDiagnostic[];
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
  /** Provenance: "provider" | "exchange_inferred" */
  currencySource?: string;
  shortName: string;
  quoteType: string;
  symbol: string;
  index: string;
  score: number;
  typeDisplay: string;
  longName: string;
  dataSource?: string;
  quoteMode?: QuoteMode;
  /** Asset kind for custom assets (e.g., "SECURITY", "CRYPTO", "OTHER") */
  assetKind?: string;
  /** True if this asset already exists in user's database */
  isExisting?: boolean;
  /** The existing asset ID if found (e.g., "SEC:AAPL:XNAS") */
  existingAssetId?: string;
}

export interface ResolvedQuote {
  currency?: string;
  price?: number;
  resolvedProviderId?: string;
}

export interface ExchangeInfo {
  mic: string;
  operatingMic: string;
  micType: "OPRT" | "SGMT";
  name: string;
  longName: string;
  countryCode: string;
  status: "ACTIVE" | "UPDATED";
  currency?: string | null;
  configured: boolean;
}

export interface MarketDataProviderInfo {
  id: string;
  name: string;
  logoFilename: string;
  lastSyncedDate: string | null; // ISO date string
  providerType?: string;
}

export interface MarketData {
  createdAt: Date;
  dataSource: string;
  date: Date;
  id: string;
  marketPrice: number;
  state: "CLOSE"; // assuming state can only be 'CLOSE', expand this as needed
  symbol: string;
  symbolProfileId: string;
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

/**
 * Result of importing activities, includes import run metadata
 */
export interface ImportActivitiesResult {
  /** The validated/imported activities */
  activities: ActivityImport[];
  /** Import run ID for tracking this batch */
  importRunId: string;
  /** Summary statistics for the import */
  summary: ImportActivitiesSummary;
}

/**
 * Summary statistics for an activity import
 */
export interface ImportActivitiesSummary {
  /** Total number of activities in the import request */
  total: number;
  /** Number of activities successfully imported */
  imported: number;
  /** Number of activities skipped (invalid or errors) */
  skipped: number;
  /** Number of duplicate activities detected and skipped */
  duplicates: number;
  /** Number of new assets created during import */
  assetsCreated: number;
  /** Whether the import was successful (no validation errors) */
  success: boolean;
  /** Human-readable reason for failure, if success is false */
  errorMessage?: string;
}

export type ValidationResult = { status: "success" } | { status: "error"; errors: string[] };

// Holding types based on Rust HoldingView model

export interface Instrument {
  id: string;
  symbol: string;
  name?: string | null;
  currency: string;
  notes?: string | null;
  quoteMode: QuoteMode;
  preferredProvider?: string | null;
  isin?: string | null;
  exchangeMic?: string | null;
  /** Canonical market instrument type (for example EQUITY or BOND). */
  instrumentType?: string | null;

  // Taxonomy-based classifications
  classifications?: AssetClassifications | null;
}

export interface MonetaryValue {
  local: number | null;
  base: number | null;
}

export interface IncompleteHoldingsAccount {
  accountId: string;
  status: "pending" | "unavailable";
  reasonCode: string;
}

export interface HoldingsListResponse {
  holdings: Holding[];
  incompleteAccounts: IncompleteHoldingsAccount[];
}

export interface Lot {
  id: string;
  positionId: string;
  acquisitionDate: string; // ISO date string
  quantity: number;
  costBasis: number;
  acquisitionPrice: number;
  acquisitionFees: number;
}

export type AssetLotSource = "TRANSACTION_LOT" | "SNAPSHOT_POSITION";

export interface AssetLotView {
  id: string;
  accountId: string;
  accountName: string;
  assetId: string;
  source: AssetLotSource;
  currency: string;
  baseCurrency?: string | null;
  valuationCurrency: string;
  quantity: number;
  originalQuantity: number;
  remainingQuantity: number;
  costBasis: number;
  costBasisBase?: number | null;
  unitCost: number;
  fees: number;
  taxes: number;
  taxesBase?: number | null;
  valuationUnitCost?: number | null;
  valuationCostBasis?: number | null;
  fxRateToBase?: number | null;
  splitRatio: number;
  contractMultiplier: number;
  acquisitionDate?: string | null;
  snapshotDate?: string | null;
  isClosed: boolean;
  closeDate?: string | null;
  disposalProceeds?: number | null;
  disposalCostBasis?: number | null;
  disposalCostBasisBase?: number | null;
  realizedPnl?: number | null;
  realizedPnlBase?: number | null;
  valuationDisposalCostBasis?: number | null;
  valuationRealizedPnl?: number | null;
}

export interface Position {
  id: string;
  accountId: string;
  assetId: string;
  quantity: number;
  averageCost: number;
  totalCostBasis: number;
  currency: string;
  inceptionDate: string; // ISO date string
  lots: Lot[];
}

export interface CashHolding {
  id: string;
  accountId: string;
  currency: string;
  amount: number;
  lastUpdated: string; // ISO date string
}

export interface Holding {
  id: string;
  holdingType: HoldingType;
  /** Explicit lifecycle state; aggregate quantity alone may net to zero. */
  isClosed?: boolean;
  accountId: string;
  instrument?: Instrument | null;
  assetKind?: AssetKind | null;
  quantity: number;
  openDate?: string | Date | null;
  lots?: Lot[] | null;
  contractMultiplier?: number | null;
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
  /** Source account IDs for aggregated holdings (portfolio/multi-account scope). Empty for single-account. */
  sourceAccountIds?: string[];
}

/**
 * Lightweight holding summary for allocation drill-down views.
 * Contains only the fields needed to display a list of holdings for a category.
 */
export interface HoldingSummary {
  id: string;
  symbol: string;
  name?: string | null;
  exchangeMic?: string | null;
  instrumentType?: string | null;
  accountName?: string | null;
  holdingType: HoldingType;
  quantity: number;
  marketValue: number; // Base currency value
  currency: string;
  weightInCategory: number; // Percentage weight within the category (0-100)
}

/**
 * Holdings within an allocation category.
 * Returned by getHoldingsByAllocation for drill-down views.
 */
export interface AllocationHoldings {
  taxonomyId: string;
  taxonomyName: string;
  categoryId: string;
  categoryName: string;
  color: string;
  holdings: HoldingSummary[];
  totalValue: number;
  currency: string;
}

/**
 * Asset interface matching the new provider-agnostic backend model
 * Note: Legacy fields (assetClass, assetSubClass, isin, profile) are stored in metadata.legacy
 * for migration purposes only. Use taxonomy system for classifications.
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
  quoteMode: "MARKET" | "MANUAL";
  quoteCcy: string; // Currency prices/valuations are quoted in
  valuationMarketPrice?: number | null;
  valuationMarketCurrency?: string | null;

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
  createdAt: string; // ISO date string
  updatedAt: string; // ISO date string
}

/** The kinds of record that can own an uploaded image. */
export type EntityImageType = "asset" | "platform" | "account" | "goal" | "payee";
/** `logo` is a square PNG (assets, platforms, accounts, payees); `cover` a wide JPEG (goals). */
export type EntityImageRole = "logo" | "cover";

/** Index entry for an uploaded image (no bytes). */
export interface EntityImageSummary {
  entityType: EntityImageType;
  entityId: string;
  role: EntityImageRole;
  /** The asset's display code; assets only. */
  displayCode: string | null;
  sha256: string;
  updatedAt: string;
}

/** An uploaded image with its bytes as base64. */
export interface EntityImage {
  id: string;
  entityType: EntityImageType;
  entityId: string;
  role: EntityImageRole;
  mimeType: string;
  dataBase64: string;
  sha256: string;
  width: number;
  height: number;
  createdAt: string;
  updatedAt: string;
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

export interface LatestQuoteSnapshot {
  quote?: Quote | null;
  isStale: boolean;
  effectiveMarketDate: string; // YYYY-MM-DD in market timezone semantics
  quoteDate?: string | null; // YYYY-MM-DD extracted from quote timestamp
  noQuoteReason?: {
    code: string;
    message: string;
  } | null;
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
  insightsOverviewLayout?: Record<string, unknown> | null;
  /** The user's own order of accounts, by id, on this device. */
  accountOrder?: string[];
  /** The user's own order of account groups, by key (`grp:<name>`, `inst:<id>`, `type:<type>`). */
  accountGroupOrder?: string[];
  /** Read-only restore state, absent on older backends. */
  restoreReconnectRequired?: boolean;
  /** Theme ID (palette and shape); absent on older backends, which show Classic. */
  themeId?: string;
  /** Gain and loss colours (green-up, red-up, red-up-blue-down), synced across devices;
   * absent on older backends, which show green up. */
  gainColors?: string;
  /** Appearance mode: light, dark or system. */
  theme: string;
  font: string;
  /** Text size name; absent on older backends, which show the default size. */
  textSize?: string;
  language: string;
  formattingRegion: string;
  /** Formatting regions for amounts in specific currencies, keyed by currency code. */
  currencyFormattingRegions?: Record<string, string>;
  baseCurrency: string;
  /** Return method shown across the app; legacy "valueReturn" reads as money-weighted. */
  defaultReturnMetric: "twr" | "irr" | "valueReturn";
  /** Yearly risk-free rate for the base currency, in percent ("6.5"); missing without one. */
  riskFreeRatePercent?: string | null;
  /** Existing base-currency investment selected as the risk-free security. */
  riskFreeAssetId?: string | null;
  timezone: string;
  onboardingCompleted: boolean;
  autoUpdateCheckEnabled: boolean;
  menuBarVisible: boolean;
  syncEnabled: boolean;
}

export interface SettingsContextType {
  settings: Settings | null;
  isLoading: boolean;
  isError: boolean;
  updateBaseCurrency: (currency: Settings["baseCurrency"]) => Promise<void>;
}

export type GoalType = "retirement" | "education" | "wedding" | "home" | "car" | "custom_save_up";
export type GoalLifecycle = "active" | "achieved" | "archived";
export type GoalHealth = "on_track" | "at_risk" | "off_track" | "not_applicable";
export type PlanKind = "retirement" | "save_up";
export type PlannerMode = "fire" | "traditional";

export interface Goal {
  id: string;
  goalType: GoalType;
  title: string;
  description?: string;
  targetAmount?: number;
  statusLifecycle: GoalLifecycle;
  statusHealth: GoalHealth;
  priority: number;
  coverImageKey?: string;
  currency?: string;
  startDate?: string;
  targetDate?: string;
  summaryCurrentValue?: number;
  summaryProgress?: number;
  projectedCompletionDate?: string;
  projectedValueAtTargetDate?: number;
  createdAt: string;
  updatedAt: string;
  summaryTargetAmount?: number;
}

/** Omission keeps the existing deadline; explicit null removes it. */
export interface GoalUpdate extends Omit<Goal, "targetDate"> {
  targetDate?: string | null;
}

export interface NewGoal {
  id?: string;
  goalType: GoalType;
  title: string;
  description?: string;
  targetAmount?: number;
  statusLifecycle?: GoalLifecycle;
  statusHealth?: GoalHealth;
  priority?: number;
  coverImageKey?: string;
  currency?: string;
  startDate?: string;
  targetDate?: string;
}

export interface GoalFundingRule {
  id: string;
  goalId: string;
  accountId: string;
  sharePercent: number;
  taxBucket?: string;
  createdAt: string;
  updatedAt: string;
}

export interface GoalFundingRuleInput {
  accountId: string;
  sharePercent: number;
  taxBucket?: string;
}

export interface GoalPlan {
  goalId: string;
  planKind: PlanKind;
  plannerMode?: PlannerMode;
  settingsJson: string;
  summaryJson: string;
  version: number;
  createdAt: string;
  updatedAt: string;
}

export interface SaveGoalPlan {
  goalId: string;
  planKind: PlanKind;
  plannerMode?: PlannerMode;
  settingsJson: string;
  summaryJson?: string;
}

export interface IncomeByAsset {
  assetId: string;
  kind: AssetKind;
  symbol: string;
  name: string;
  /** Income of every type. */
  income: number;
  /** The part of `income` that is dividends. */
  dividendIncome: number;
}

export interface IncomeByAccount {
  accountId: string;
  accountName: string;
  byMonth: Record<string, number>;
  total: number;
}

export interface IncomeSummary {
  period: string;
  byMonth: Record<string, number>;
  byType: Record<string, number>;
  byAsset: Record<string, IncomeByAsset>;
  byCurrency: Record<string, number>; // In each currency
  byCurrencyBase: Record<string, number>; // Converted to the base currency
  byAccount: Record<string, IncomeByAccount>;
  totalIncome: number;
  currency: string;
  monthlyAverage: number;
  yoyGrowth: number | null; // Changed from optional to nullable
  /** Currencies with no exchange rate to `currency`, left out of the converted totals. */
  unconvertedCurrencies: string[];
}

export interface IncomeReportHolding {
  assetId: string;
  symbol: string;
  name: string;
  /** Interest on cash rather than income of an investment. */
  isCash: boolean;
  received: number;
  share: number | null;
  nextYear: number | null;
  yieldOnValue: number | null;
  yieldOnCost: number | null;
  /** Held now, but for less than a year: too short for an estimate. */
  isShortHistory: boolean;
}

/** A month's income of one asset in one account. */
export interface IncomeReportItem {
  assetId: string;
  symbol: string;
  accountId: string;
  /** Empty for an account that never recorded income. */
  accountName: string;
  received: number;
  estimated: number;
}

/** A payment expected on one day, over every account. */
export interface IncomeUpcomingPayment {
  date: string;
  assetId: string;
  symbol: string;
  name: string;
  isCash: boolean;
  amount: number;
  /** The amount is an estimate, even of an announced dividend. */
  isEstimate: boolean;
  /** Present when the dividend is announced. */
  exDate: string | null;
}

export interface IncomeReportMonth {
  /** `YYYY-MM` */
  month: string;
  received: number;
  estimated: number;
  previous: number;
  items: IncomeReportItem[];
}

/** Income over a period, both days included. Ratios are fractions. */
export interface IncomeReport {
  currency: string;
  startDate: string | null;
  endDate: string;
  received: number;
  dividends: number;
  interest: number;
  otherIncome: number;
  /** The same dates a year earlier; null for all time. */
  previous: number | null;
  growth: number | null;
  /** The last 12 months of payments made again on what is held now. */
  nextYear: number | null;
  /** The payments expected in the next 12 months, first to last, whatever the period. */
  upcoming: IncomeUpcomingPayment[];
  /** Holdings that paid but were held for less than a year: not in `nextYear`. */
  shortHistoryCount: number;
  yieldOnValue: number | null;
  yieldOnCost: number | null;
  holdings: IncomeReportHolding[];
  /** Every month of the period, then of the next 12 when it reaches today. */
  months: IncomeReportMonth[];
  /** Currencies with no exchange rate to `currency`, left out of every amount. */
  unconvertedCurrencies: string[];
  incompleteAccounts: IncompleteHoldingsAccount[];
}

// Define custom DateRange type matching react-day-picker's
export interface DateRange {
  from: Date | undefined;
  to: Date | undefined;
}

export type TimePeriod = "1D" | "1W" | "1M" | "3M" | "6M" | "YTD" | "1Y" | "5Y" | "ALL";

export interface FxConversionIssue {
  itemId: string;
  fromCurrency: string;
  toCurrency: string;
}

export type ValuationStatus = "complete" | "partialUnpriced" | "unavailable";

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
  bookBasis: number;
  netContribution: number;
  cashBalanceBase: number;
  investmentMarketValueBase: number;
  totalValueBase: number;
  costBasisBase: number;
  bookBasisBase: number;
  netContributionBase: number;
  externalInflowBase: number;
  externalOutflowBase: number;
  externalFlowSource:
    | "NO_FLOW"
    | "UNKNOWN"
    | "CASH_AMOUNT"
    | "QUOTE_DERIVED_MARKET_VALUE"
    | "COST_BASIS_FALLBACK"
    | "REMOVED_LOT_BASIS_FALLBACK"
    | "LEGACY_ACTIVITY_AMOUNT_FALLBACK"
    | "UNKNOWN_BOUNDARY_TRANSFER"
    | "UNPRICED_HOLDINGS_TRANSITION"
    | "ACTIVITY_DERIVED"
    | "STORED_GROSS"
    | "NET_CONTRIBUTION_FALLBACK"
    | "MIXED"
    | "MIXED_EXACT";
  performanceEligibleValueBase: number;
  valueStatus: ValuationStatus;
  basisStatus: BasisStatus;
  calculatedAt: string;
}

export interface CurrentAccountValuation {
  /** Amounts are known subtotals unless complete. */
  valueStatus?: ValuationStatus;
  accountValueStatus?: ValuationStatus;
  missingFx?: FxConversionIssue[];
  accountId: string;
  accountCurrency: string;
  baseCurrency: string;
  fxRateToBase: number | null;
  cashBalance: number;
  investmentMarketValue: number;
  totalValue: number;
  cashBalanceBase: number;
  investmentMarketValueBase: number;
  totalValueBase: number;
  sourceDataAsOf: string | null;
  calculatedAt: string;
  warnings: string[];
}

export interface CurrentValuationSplit {
  currency: string;
  valueBase: number;
  valueLocal?: number | null;
  percentage: number;
}

export interface CurrentValuationSummary {
  /** Amounts are known subtotals unless complete. */
  valueStatus?: ValuationStatus;
  missingFx?: FxConversionIssue[];
  scopeId: string;
  baseCurrency: string;
  cashBalanceBase: number;
  investmentMarketValueBase: number;
  totalValueBase: number;
  holdingsCount: number;
  accountCount: number;
  currencySplit: CurrentValuationSplit[];
  cashCurrencySplit: CurrentValuationSplit[];
  sourceDataAsOf: string | null;
  calculatedAt: string;
  warnings: string[];
}

export interface CurrentValuationResponse {
  summary: CurrentValuationSummary;
  accounts: CurrentAccountValuation[];
}

export interface AccountValueSource {
  accountId: string;
  totalValue?: number | null;
  totalValueBase?: number | null;
  fxRateToBase?: number | null;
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

export type NewContributionLimit = Omit<ContributionLimit, "id" | "createdAt" | "updatedAt">;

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

export type ContributionTreatment =
  | "counted"
  | "excludedByUser"
  | "internalTransfer"
  | "notExternal";

export interface ContributionActivityDetail {
  id: string;
  accountId: string;
  activityType: string;
  activityInstant: string;
  amount: number | null;
  currency: string;
  countedAmount: number;
  treatment: ContributionTreatment;
  canExclude: boolean;
}

export interface ContributionLimitDetails {
  limit: ContributionLimit;
  calculation: DepositsCalculation;
  activities: ContributionActivityDetail[];
}

// Renamed from CumulativeReturn to match Rust struct ReturnData
export interface ReturnData {
  date: string; // Changed from CumulativeReturn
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
export type PerformanceFlowKnowledge = "confirmed" | "inferred" | "missing";

/** The gain and capital of the accounts of one tracking mode in a mixed scope. */
export interface PerformanceAmountsPart {
  tracking: "TRANSACTIONS" | "HOLDINGS";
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

export type PerformanceSummaryProfile = "full" | "summary" | "dashboard";

export interface PerformanceScopeDescriptor {
  id: string;
  currency: string;
}

export interface PerformancePeriod {
  startDate?: string | null;
  endDate?: string | null;
}

export type BasisStatus = "complete" | "partialUnknown" | "unknown" | "notApplicable";

export type PerformanceSummaryBasis = "marketValue" | "bookBasis" | "mixed" | "notApplicable";

export type PerformanceSummaryStatus = "complete" | "unavailable";

export interface PerformanceSummary {
  amount?: number | null;
  basis: PerformanceSummaryBasis;
  quality: PerformanceDataQuality["status"];
  amountStatus: PerformanceSummaryStatus;
  basisStatus: BasisStatus;
  reasons: string[];
}

/** One way of measuring return; `period` is missing when the scope cannot support it. */
export interface PerformanceReturnView {
  period?: number | null;
  /** Yearly rate: the same return over a year, from one year of history. ROI has none. */
  annualized?: number | null;
  /** Cumulative curve, filled for history requests only. */
  series?: ReturnData[];
  unavailableReason?: string | null;
  /** Stable code of `unavailableReason`, for showing translated text. */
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

export type PerformanceReturnViewKey = keyof PerformanceReturns;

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
  | "UNDER_A_YEAR"
  | "INCOMPLETE_HISTORY"
  | "NO_DRAWDOWN"
  | "NO_VOLATILITY"
  | "NO_LOSSES"
  | "TOTAL_LOSS"
  /** The risk-free rate is set for the base currency, and the line is in another. */
  | "OTHER_CURRENCY"
  /** Sortino with a security or a nonzero fixed rate: no return fell below its target. */
  | "NONE_BELOW_RISK_FREE"
  | "RISK_FREE_PRICES_MISSING";

export interface PerformanceRisk {
  volatility?: number | null;
  maxDrawdown?: number | null;
  peakDate?: string | null;
  troughDate?: string | null;
  recoveryDate?: string | null;
  drawdownDurationDays?: number | null;
  /** Yearly time-weighted return over the max drawdown; from one year of history. */
  calmarRatio?: number | null;
  /** Yearly time-weighted return less the risk-free rate, over sharpeVolatility for a security source and volatility otherwise. */
  sharpeRatio?: number | null;
  /** Yearly time-weighted return less the risk-free rate, over the downside deviation below each period's share of it. */
  sortinoRatio?: number | null;
  /** Fixed yearly rate or the security's annualized return over the measured window (0.065 for 6.5%). */
  riskFreeRate?: number | null;
  /** Selected security, including when its return is unavailable. */
  riskFreeAsset?: { id: string; name: string } | null;
  /** Annualized volatility of excess returns for Sharpe with a security. */
  sharpeVolatility?: number | null;
  /** Why each ratio is missing, when the risk figures were computed. */
  calmarUnavailableReason?: RiskRatioNote | null;
  sharpeUnavailableReason?: RiskRatioNote | null;
  sortinoUnavailableReason?: RiskRatioNote | null;
  /** Number of returns the risk figures are computed from. */
  periodCount?: number | null;
}

export interface PerformanceDataQuality {
  status: "ok" | "partial" | "noData" | "notApplicable";
  warnings?: string[];
  notApplicableReasons?: string[];
}

export interface PerformanceSummaryScope {
  accountIds: string[];
  /** A scope of one account in the account's own currency, as its page reports it. */
  reportingCurrency?: "account";
}

export type PerformanceSummaryMap = Record<string, PerformanceResult>;

export type RealizedSaleKind =
  | "SELL"
  | "BUY"
  | "TRANSFER_IN"
  | "OPTION_EXPIRY"
  | "RETURN_OF_CAPITAL";

/** One activity that closed lots, with the slices it closed added up. */
export interface RealizedSale {
  activityId: string;
  accountId: string;
  assetId: string;
  symbol?: string | null;
  assetName?: string | null;
  kind: RealizedSaleKind;
  date: string;
  quantity: number;
  /** In the scope's base currency; null when a slice has no known base amount. */
  costBasis?: number | null;
  proceeds?: number | null;
  realizedGain?: number | null;
  costBasisMethod: string;
}

export interface RealizedSales {
  currency: string;
  /** Newest first. */
  sales: RealizedSale[];
  /** Accounts in the scope whose lots come from holdings snapshots, not activities. */
  holdingsAccountCount: number;
  /** Accounts whose sales may be missing or out of date, as Holdings reports them. */
  incompleteAccounts: IncompleteHoldingsAccount[];
}

export interface NewAsset {
  id?: string;
  kind: string;
  name?: string;
  displayCode?: string;
  isActive: boolean;
  quoteMode: string;
  quoteCcy: string;
  instrumentType?: string;
  /** Provider quote type (e.g. "MUTUALFUND") that `instrumentType` collapses; classifies the new asset. */
  instrumentTypeLabel?: string;
  instrumentSymbol?: string;
  instrumentExchangeMic?: string;
  providerId?: string;
  providerSymbol?: string;
  providerConfig?: Record<string, unknown> | null;
  notes?: string;
}

export interface ImportAssetCandidate {
  key: string;
  accountId: string;
  symbol: string;
  currency?: string;
  instrumentType?: string;
  quoteCcy?: string;
  quoteMode?: string;
  exchangeMic?: string;
  isin?: string;
  providerId?: string;
  providerSymbol?: string;
  /** Instrument name from the import file, used when no provider names a new asset. */
  name?: string;
}

export type ImportAssetPreviewStatus =
  | "EXISTING_ASSET"
  | "AUTO_RESOLVED_NEW_ASSET"
  | "NEEDS_FIXING";

export interface ImportAssetPreviewItem {
  key: string;
  status: ImportAssetPreviewStatus;
  resolutionSource: string;
  reviewSymbol?: string;
  assetId?: string;
  draft?: NewAsset;
  errors?: Record<string, string[]>;
  warnings?: Record<string, string[]>;
}

export interface UpdateAssetProfile {
  id: string;
  displayCode?: string | null;
  name?: string | null;
  notes?: string | null;
  kind?: AssetKind | null;
  quoteMode?: QuoteMode | null;
  quoteCcy?: string | null;
  instrumentType?: string | null;
  instrumentExchangeMic?: string | null;
  providerConfig?: Record<string, unknown> | null;
  metadata?: Record<string, unknown> | null;
}

// Rename ComparisonItem to TrackedItem
export interface TrackedItem {
  id: string;
  type: "account" | "symbol";
  name: string;
  accountScope?: AccountScope;
}

// Addon Store Types
export interface AddonStoreListing {
  id: string;
  name: string;
  version: string;
  description: string;
  author: string;
  downloadUrl: string;
  downloads: number;
  rating: number;
  reviewCount: number;
  status?: "active" | "inactive" | "deprecated" | "coming-soon";
  lastUpdated: string;
  releaseNotes: string;
  changelogUrl: string;
  images: string[];
  /** Classification tags for filtering */
  tags?: string[];
}

export interface UpdateInfo {
  currentVersion: string;
  latestVersion: string;
  notes?: string;
  pubDate?: string;
  isAppStoreBuild: boolean;
  storeUrl?: string;
  changelogUrl?: string;
  screenshots?: string[];
  /** Set when something other than the app installs updates. */
  externalUpdateSource?: ExternalUpdateSource | null;
}

/** How updates arrive when the in-app updater must leave them to something else. */
export type ExternalUpdateSource =
  | { kind: "packager"; explanation: string }
  | { kind: "flatpak" }
  | { kind: "packageManager" };

// Institution/Broker type
export interface Institution {
  id: string;
  name: string | null;
  url: string;
  externalId: string | null;
  /** "INSTITUTION" for the user's own, else as Connect sets it. */
  kind: string;
  logoUrl?: string | null;
}

// ============================================================================
// Import Run Types
// ============================================================================

export type ImportRunType = "SYNC" | "IMPORT";
export type ImportRunMode = "INITIAL" | "INCREMENTAL" | "BACKFILL" | "REPAIR";
export type ImportRunStatus = "RUNNING" | "APPLIED" | "NEEDS_REVIEW" | "FAILED" | "CANCELLED";
export type ReviewMode = "NEVER" | "ALWAYS" | "IF_WARNINGS";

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

export type SyncStatus = "IDLE" | "RUNNING" | "NEEDS_REVIEW" | "FAILED";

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
// Alternative Assets Types
// ============================================================================

/**
 * Alternative asset kind for API requests (lowercase variants)
 */
export type AlternativeAssetKindApi =
  | "property"
  | "vehicle"
  | "collectible"
  | "precious"
  | "liability"
  | "other";

/**
 * Request to create a new alternative asset (property, vehicle, collectible, etc.)
 * All monetary values are decimal strings to preserve precision.
 *
 * NOTE: Alternative assets don't create accounts or activities - just asset + quotes.
 */
export interface CreateAlternativeAssetRequest {
  /** The kind of alternative asset */
  kind: AlternativeAssetKindApi;
  /** User-provided name for the asset */
  name: string;
  /** Currency code (e.g., "USD", "EUR") */
  currency: string;
  /** Current total value as decimal string */
  currentValue: string;
  /** Valuation date in ISO format (YYYY-MM-DD) */
  valueDate: string;
  /** Optional purchase price as decimal string - for gain calculation */
  purchasePrice?: string;
  /** Optional purchase date in ISO format */
  purchaseDate?: string;
  /** Kind-specific metadata (e.g., property_type, metal_type, unit) */
  metadata?: Record<string, string>;
  /** For liabilities: optional ID of the financed asset (UI-only linking) */
  linkedAssetId?: string;
  /** For liabilities: the loan as entered; loan fields are not accepted in `metadata`. */
  loan?: LoanSetup;
}

/**
 * Response after creating an alternative asset
 */
export interface CreateAlternativeAssetResponse {
  /** Generated asset ID with prefix (e.g., "PROP-a1b2c3d4") */
  assetId: string;
  /** ID of the initial valuation quote */
  quoteId: string;
}

/**
 * Request to update the valuation of an alternative asset
 */
export interface UpdateValuationRequest {
  /** New value as decimal string */
  value: string;
  /** Valuation date in ISO format (YYYY-MM-DD) */
  date: string;
  /** Optional notes about this valuation */
  notes?: string;
}

/**
 * Response after updating a valuation
 */
export interface UpdateValuationResponse {
  /** ID of the created quote */
  quoteId: string;
  /** The valuation date */
  valuationDate: string;
  /** The value as decimal string */
  value: string;
}

/**
 * Request to link a liability to an asset (UI-only aggregation)
 */
export interface LinkLiabilityRequest {
  /** ID of the property/vehicle to link to */
  targetAssetId: string;
}

/**
 * Information about a stale asset valuation
 */
export interface StaleAssetInfo {
  /** Asset ID */
  assetId: string;
  /** Asset name (if available) */
  name?: string;
  /** Date of the last valuation (ISO format) */
  valuationDate: string;
  /** Number of days since last valuation */
  daysStale: number;
}

/**
 * Individual item in the assets or liabilities breakdown
 */
export interface BreakdownItem {
  /** Category key (e.g., "cash", "investments", "properties") */
  category: string;
  /** Display name */
  name: string;
  /** Value in base currency (positive magnitude) */
  value: number;
  /** Optional: asset ID for individual items */
  assetId?: string;
  /** First day the item carried a balance (YYYY-MM-DD), when known. */
  firstValueDate?: string;
  /** Individual items rolled up into this category, for drill-down. */
  children?: BreakdownItem[];
}

/**
 * Assets section of the balance sheet
 */
export interface AssetsSection {
  /** Total assets value in base currency */
  total: number;
  /** Breakdown by category */
  breakdown: BreakdownItem[];
}

/**
 * Liabilities section of the balance sheet
 */
export interface LiabilitiesSection {
  /** Total liabilities value in base currency */
  total: number;
  /** Breakdown by individual liability */
  breakdown: BreakdownItem[];
}

/**
 * Response containing net worth calculation - structured as a balance sheet
 */
export interface NetWorthResponse {
  /** Totals and breakdowns are known subtotals unless complete. */
  valueStatus?: ValuationStatus;
  missingFx?: FxConversionIssue[];
  /** As-of date for the calculation (ISO format) */
  date: string;
  /** Assets section with total and breakdown */
  assets: AssetsSection;
  /** Liabilities section with total and breakdown */
  liabilities: LiabilitiesSection;
  /** Net worth (assets - liabilities) */
  netWorth: number;
  /** Base currency used for the calculation */
  currency: string;
  /** Oldest valuation date used in the calculation */
  oldestValuationDate?: string;
  /** Assets with valuations older than 90 days */
  staleAssets: StaleAssetInfo[];
}

/**
 * Single point in net worth history.
 * Provides component-level breakdown for accurate gain calculation.
 */
export interface NetWorthHistoryPoint {
  valueStatus?: ValuationStatus;
  missingFx?: FxConversionIssue[];
  /** Date of this data point (ISO format) */
  date: string;

  // Component values
  /** Portfolio value from aggregated real-account valuations */
  portfolioValue: number;
  /** Alternative assets value (properties, vehicles, collectibles, etc.) */
  alternativeAssetsValue: number;
  /** Total liabilities (positive magnitude, subtracted for net worth) */
  totalLiabilities: number;

  // Totals
  /** Total assets = portfolio_value + alternative_assets_value */
  totalAssets: number;
  /** Net worth (assets - liabilities) */
  netWorth: number;

  // For gain calculation
  /** Cumulative net contributions (deposits - withdrawals) from portfolio */
  netContribution: number;

  /**
   * Per-category / per-liability values at this date.
   * Keys mirror the point-in-time breakdown: asset category keys (`cash`,
   * `investments`, `properties`, ...) for aggregated asset categories, and the
   * individual liability id (matching `BreakdownItem.assetId`) for each liability.
   */
  breakdown: Record<string, number>;

  /** Currency */
  currency: string;
}

/**
 * Alternative asset holding with valuation details.
 * Simplified model: no account, no activities, just asset + quotes.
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
  purchasePrice?: string;
  /** Purchase date if available (from metadata) */
  purchaseDate?: string;
  /** Unrealized gain (market_value - purchase_price) */
  unrealizedGain?: string;
  /** Unrealized gain percentage */
  unrealizedGainPct?: string;
  /** Date of the latest valuation (ISO format) */
  valuationDate: string;
  /** Kind-specific metadata */
  metadata?: Record<string, unknown>;
  /** For liabilities: linked asset ID if any */
  linkedAssetId?: string;
  /** Asset notes */
  notes?: string | null;
  /** For liabilities: what the card shows, from the calculation that values it */
  loan?: LoanSummary | null;
}

/** A liability's terms in effect and its milestones, as Holdings values it. */
export interface LoanSummary {
  /** Null means no balance is available; original principal is an unconfirmed fallback. */
  balanceSource?: "recorded" | "schedule" | "original" | null;
  /** The balance follows a payment schedule rather than manual updates. */
  scheduled: boolean;
  originalAmount: number | null;
  annualRate: number | null;
  paymentAmount: number | null;
  frequency: "monthly" | "biweekly" | "accelerated_biweekly" | null;
  /** When principal and accrued interest are settled; null while a residual remains. */
  payoffDate: string | null;
  renewalMaturity: string | null;
}

/**
 * Property-specific metadata fields
 */
export interface PropertyMetadata {
  propertyType?: "residence" | "rental" | "land" | "commercial";
  address?: string;
  purchasePrice?: string;
  purchaseDate?: string;
  purchaseCurrency?: string;
}

/**
 * Vehicle-specific metadata fields
 */
export interface VehicleMetadata {
  vehicleType?: "car" | "motorcycle" | "boat" | "rv";
  purchasePrice?: string;
  purchaseDate?: string;
}

/**
 * Collectible-specific metadata fields
 */
export interface CollectibleMetadata {
  collectibleType?: "art" | "wine" | "watch" | "jewelry" | "memorabilia";
  purchasePrice?: string;
  purchaseDate?: string;
}

/**
 * Physical precious metals-specific metadata fields
 */
export interface PreciousMetalMetadata {
  metalType?: "gold" | "silver" | "platinum" | "palladium";
  unit?: "oz" | "g" | "kg";
  purchasePricePerUnit?: string;
  purchaseDate?: string;
}

/**
 * Liability-specific metadata fields
 */
export interface LiabilityMetadata {
  liabilityType?:
    | "mortgage"
    | "auto_loan"
    | "student_loan"
    | "credit_card"
    | "personal_loan"
    | "heloc";
  linkedAssetId?: string;
  originalAmount?: string;
  originationDate?: string;
  interestRate?: string;
}

/**
 * User configuration for net worth view
 */
export interface NetWorthConfig {
  includeInvestments: boolean;
  includeProperties: boolean;
  includeVehicles: boolean;
  includeCollectibles: boolean;
  includePreciousMetals: boolean;
  includeOtherAssets: boolean;
  includeLiabilities: boolean;
}

// ============================================================================
// Taxonomy Types
// ============================================================================

/**
 * Taxonomy - a classification system (e.g., "Asset Classes", "Regions", "Industries")
 */
export type TaxonomyScope = "asset" | "activity";

export interface Taxonomy {
  id: string;
  name: string;
  color: string;
  description?: string | null;
  isSystem: boolean;
  isSingleSelect: boolean;
  sortOrder: number;
  createdAt: string;
  updatedAt: string;
  /** What entity kind this taxonomy classifies. Defaults to "asset" for backwards compat. */
  scope: TaxonomyScope;
}

/**
 * Category within a taxonomy (hierarchical)
 */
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
  /** Optional Lucide icon name for UI display (used by spending categories). */
  icon?: string | null;
}

/**
 * Taxonomy with its categories
 */
export interface TaxonomyWithCategories {
  taxonomy: Taxonomy;
  categories: TaxonomyCategory[];
}

/**
 * Assignment of an asset to a taxonomy category
 */
export interface AssetTaxonomyAssignment {
  id: string;
  assetId: string;
  taxonomyId: string;
  categoryId: string;
  weight: number; // basis points: 10000 = 100%
  source: string; // "manual", "provider", "inferred"
  createdAt: string;
  updatedAt: string;
}

/**
 * Create a new taxonomy
 */
export interface NewTaxonomy {
  id?: string | null;
  name: string;
  color: string;
  description?: string | null;
  isSystem: boolean;
  isSingleSelect: boolean;
  sortOrder: number;
  scope?: TaxonomyScope;
}

/**
 * Create a new category
 */
export interface NewTaxonomyCategory {
  id?: string | null;
  taxonomyId: string;
  parentId?: string | null;
  name: string;
  key: string;
  color: string;
  description?: string | null;
  sortOrder: number;
  icon?: string | null;
}

/**
 * Create a new asset taxonomy assignment
 */
export interface NewAssetTaxonomyAssignment {
  id?: string | null;
  assetId: string;
  taxonomyId: string;
  categoryId: string;
  weight: number; // basis points: 10000 = 100%
  source: string;
}

/**
 * JSON format for taxonomy import/export (Portfolio Performance compatible)
 */
export interface TaxonomyJson {
  name: string;
  color: string;
  categories: TaxonomyCategoryJson[];
  instruments?: TaxonomyInstrumentMappingJson[];
}

/**
 * Category in JSON format (recursive children structure)
 */
export interface TaxonomyCategoryJson {
  name: string;
  key: string;
  color: string;
  description?: string | null;
  children: TaxonomyCategoryJson[];
}

/**
 * Instrument mapping in taxonomy JSON
 */
export interface TaxonomyInstrumentMappingJson {
  isin?: string | null;
  symbol?: string | null;
  categoryKey: string;
  weight: number;
}

// Asset classifications from taxonomy system
export interface AssetClassifications {
  assetType?: TaxonomyCategory | null;
  riskCategory?: TaxonomyCategory | null;
  assetClasses: CategoryWithWeight[];
  sectors: CategoryWithWeight[];
  regions: CategoryWithWeight[];
  customGroups: CategoryWithWeight[];
}

// Simple reference to a category with just id and name (for top-level lookups)
export interface CategoryRef {
  id: string;
  name: string;
}

export interface CategoryWithWeight {
  category: TaxonomyCategory;
  // The top-level ancestor category (for hierarchical taxonomies like GICS)
  // Used for filtering when allocations are rolled up to top-level
  topLevelCategory: CategoryRef;
  weight: number; // 0-100 percentage
}

// Migration status
export interface MigrationStatus {
  needed: boolean;
  assetsWithLegacyData: number;
  assetsAlreadyMigrated: number;
}

// Portfolio allocation types for taxonomy-based breakdowns
export interface CategoryAllocation {
  categoryId: string;
  categoryName: string;
  color: string;
  value: number; // Base currency value
  percentage: number; // 0-100
  children?: CategoryAllocation[]; // Child allocations for drill-down
  isResidual?: boolean; // True for the synthetic "rest of the parent" drill-down child
}

export interface TaxonomyAllocation {
  taxonomyId: string;
  taxonomyName: string;
  color: string;
  categories: CategoryAllocation[];
}

export interface PortfolioAllocations {
  assetClasses: TaxonomyAllocation;
  sectors: TaxonomyAllocation;
  regions: TaxonomyAllocation;
  riskCategory: TaxonomyAllocation;
  securityTypes: TaxonomyAllocation;
  customGroups: TaxonomyAllocation[];
  totalValue: number;
}

export interface MigrationResult {
  sectorsMigrated: number;
  countriesMigrated: number;
  assetsProcessed: number;
  errors: string[];
}

// ============================================================================
// Tracking Mode Types
// ============================================================================

/**
 * Tracking mode for an account - determines how holdings are tracked.
 * Matches the backend TrackingMode enum.
 */
export type TrackingMode = "TRANSACTIONS" | "HOLDINGS" | "NOT_SET";

// ============================================================================
// AI Provider Types
// ============================================================================

/**
 * Model capabilities from the catalog.
 */
export interface ModelCapabilities {
  tools: boolean;
  thinking: boolean;
  vision: boolean;
  /** Whether the model supports streaming responses. */
  streaming: boolean;
}

/**
 * Capability overrides for a specific model (tools/streaming/vision).
 * User can set these for fetched/unknown models that aren't in the catalog.
 */
export interface ModelCapabilityOverrides {
  tools?: boolean;
  thinking?: boolean;
  vision?: boolean;
  streaming?: boolean;
}

/**
 * A model in the merged view returned to the UI.
 */
export interface MergedModel {
  id: string;
  /** Display name (may differ from id for fetched models). */
  name?: string;
  capabilities: ModelCapabilities;
  /** Whether this model is from the catalog (true) or dynamically fetched (false). */
  isCatalog: boolean;
  /** Whether this model is marked as a user favorite. */
  isFavorite: boolean;
  /** Whether capabilities have user overrides applied. */
  hasCapabilityOverrides: boolean;
}

/**
 * Connection field definition for provider configuration UI.
 */
export interface ConnectionField {
  key: string;
  label: string;
  type: string;
  placeholder: string;
  required: boolean;
  helpUrl?: string;
}

/**
 * Capability metadata from the catalog.
 */
export interface CapabilityInfo {
  name: string;
  description: string;
  icon: string;
}

/**
 * Catalog-defined generation tuning defaults for a provider. Any field can be
 * partially overridden by the user via `ProviderTuningOverrides`.
 *
 * Validation bounds (server-side, when overrides are persisted):
 * - `temperature`: 0.0 – 2.0
 * - `maxTokens` / `maxTokensThinking`: 256 – 131072
 */
export interface ProviderTuning {
  /** Sampling temperature. Lower values → more deterministic output. */
  temperature?: number;
  /** Maximum output tokens per response (safety cap). */
  maxTokens?: number;
  /** Max tokens when the model's thinking/reasoning mode is enabled. */
  maxTokensThinking?: number;
  /**
   * Provider-specific raw JSON (Ollama's `num_ctx`/`repeat_penalty`, Gemini's
   * `safetySettings`, etc.). Catalog-only — not user-editable.
   */
  extraOptions?: Record<string, unknown>;
}

/**
 * User-provided tuning overrides. Any field left undefined falls back to the
 * catalog default.
 *
 * `extraOptionOverrides` is a per-key merge onto the catalog's `extraOptions`.
 * Only primitive values (number, boolean, string, or null to reset) are
 * accepted — complex shapes (arrays, objects like Gemini's `safetySettings`)
 * remain catalog-only.
 */
export interface ProviderTuningOverrides {
  temperature?: number;
  maxTokens?: number;
  maxTokensThinking?: number;
  extraOptionOverrides?: Record<string, number | boolean | string | null>;
}

/**
 * A provider in the merged view returned to the UI.
 * Combines catalog data with user settings and computed fields.
 */
export interface MergedProvider {
  // From catalog (immutable)
  id: string;
  name: string;
  type: string;
  icon: string;
  description: string;
  envKey: string;
  connectionFields: ConnectionField[];
  models: MergedModel[];
  defaultModel: string;
  documentationUrl: string;

  // From user settings (mutable)
  enabled: boolean;
  favorite: boolean;
  selectedModel?: string;
  customUrl?: string;
  priority: number;
  /** User's favorite model IDs (including fetched models not in catalog). */
  favoriteModels: string[];
  /** Capability overrides for specific models. */
  modelCapabilityOverrides: Record<string, ModelCapabilityOverrides>;
  /** Allowlist of tool IDs that this provider can use. null = all tools enabled. */
  toolsAllowlist?: string[] | null;

  // Computed
  hasApiKey: boolean;
  isDefault: boolean;
  /** Whether this provider supports dynamic model listing via API. */
  supportsModelListing: boolean;

  // Tuning (three views: what ships, what user changed, what runtime uses)
  /** Catalog tuning defaults for this provider (immutable reference). */
  catalogTuning?: ProviderTuning;
  /** User-supplied overrides; undefined means the user hasn't customized. */
  tuningOverrides?: ProviderTuningOverrides;
  /** Effective tuning the runtime will use (catalog merged with overrides). */
  resolvedTuning?: ProviderTuning;
}

/**
 * The complete merged response returned to the UI.
 */
export interface AiProvidersResponse {
  providers: MergedProvider[];
  capabilities: Record<string, CapabilityInfo>;
  defaultProvider?: string;
}

/**
 * Update for a single model's capability overrides.
 */
export interface ModelCapabilityOverrideUpdate {
  /** The model ID to update. */
  modelId: string;
  /** The capability overrides to set. Use undefined to remove overrides for this model. */
  overrides?: ModelCapabilityOverrides;
}

/**
 * Request to update a single provider's settings.
 */
export interface UpdateProviderSettingsRequest {
  providerId: string;
  enabled?: boolean;
  favorite?: boolean;
  selectedModel?: string;
  customUrl?: string;
  priority?: number;
  /** Set capability overrides for a specific model. */
  modelCapabilityOverride?: ModelCapabilityOverrideUpdate;
  /** Update the list of favorite models (replaces the entire list). */
  favoriteModels?: string[];
  /** Update tools allowlist. null = all tools enabled, [] = no tools, [...] = only specified tools. */
  toolsAllowlist?: string[] | null;
  /** Update user tuning overrides. null = reset to catalog defaults, {} or partial = set. */
  tuningOverrides?: ProviderTuningOverrides | null;
}

/**
 * Request to set the default provider.
 */
export interface SetDefaultProviderRequest {
  providerId?: string;
}

/**
 * Model info returned from provider API.
 */
export interface FetchedModel {
  id: string;
  name?: string;
  /** From the provider's model metadata, or the provider's defaults. */
  capabilities?: ModelCapabilities;
}

/**
 * Response from model listing.
 */
export interface ListModelsResponse {
  models: FetchedModel[];
  supportsListing: boolean;
}

// ============================================================================
// Health Center Types
// ============================================================================

/**
 * Severity level for health issues.
 */
export type HealthSeverity = "INFO" | "WARNING" | "ERROR" | "CRITICAL";

/**
 * Category of health issue.
 */
export type HealthCategory =
  | "PRICE_STALENESS"
  | "FX_INTEGRITY"
  | "CLASSIFICATION"
  | "DATA_CONSISTENCY"
  | "ACCOUNT_CONFIGURATION"
  | "SETTINGS_CONFIGURATION";

/**
 * Navigation action for health issue resolution.
 */
export interface NavigateAction {
  route: string;
  query?: Record<string, unknown>;
  label: string;
}

/**
 * Fix action for health issue resolution.
 */
export interface FixAction {
  id: string;
  label: string;
  /** Arbitrary JSON payload (e.g. an array of asset IDs); shape varies by action id. */
  payload: unknown;
}

/**
 * An item affected by a health issue.
 */
export interface AffectedItem {
  id: string;
  name: string;
  symbol?: string;
  route?: string;
}

/** Stable engine reason code and raw interpolation values. */
export interface ActivityReason {
  code: string;
  params?: Record<string, string>;
}

export interface EngineActivityIssue {
  activityId: string;
  kind: "REJECTED" | "OVERSOLD" | "MISSING_AMOUNT";
  message: string;
  reason?: ActivityReason;
}

/** A single supporting-evidence row for a diagnostic. */
export interface Evidence {
  label: string;
  value: string;
  route?: string;
  activityIssue?: EngineActivityIssue;
}

/**
 * An ordered remediation action attached to a diagnostic.
 *
 * Serialized flat with a `kind` discriminator: `fix` carries the {@link FixAction}
 * fields (id/label/payload); `navigate` carries the {@link NavigateAction} fields
 * (route/query/label).
 */
export type DiagnosticAction = { primary: boolean } & (
  | ({ kind: "fix" } & FixAction)
  | ({ kind: "navigate" } & NavigateAction)
);

export type DiagnosticDomain =
  | "unknown"
  | "accountSetup"
  | "ledger"
  | "marketData"
  | "fx"
  | "classification"
  | "generatedData"
  | "performanceInputs";

export type DiagnosticLevel = "source" | "generated" | "workflow";

export interface HealthImpact {
  affectedCount?: number;
  affectedMvPct?: number;
  amount?: number;
  currency?: string;
  description?: string;
}

export interface HealthEntityRef {
  kind: string;
  id: string;
  label?: string;
  route?: string;
}

export interface HealthDateRange {
  start: string;
  end: string;
}

/**
 * A structured diagnostic: root cause, supporting evidence, and ordered actions.
 */
export interface HealthDiagnostic {
  fingerprint: string;
  domain: DiagnosticDomain;
  level: DiagnosticLevel;
  severity: HealthSeverity;
  code: string;
  /** Stable copy key; `issue:<code>` reuses the issue's translated title/message. */
  messageKey?: string;
  params?: Record<string, unknown>;
  title: string;
  explanation: string;
  impact?: HealthImpact;
  entities: HealthEntityRef[];
  date?: string;
  dateRange?: HealthDateRange;
  evidence: Evidence[];
  actions: DiagnosticAction[];
}

/**
 * A single health issue detected by the health center.
 */
export interface HealthIssue {
  id: string;
  severity: HealthSeverity;
  category: HealthCategory;
  title: string;
  message: string;
  /** Stable message code; when present the frontend renders health:issues.<code>.* */
  code?: string;
  /** Interpolation params for the translated title/message (count, symbol, dates, …). */
  params?: Record<string, unknown>;
  affectedCount: number;
  affectedMvPct?: number;
  fixAction?: FixAction;
  navigateAction?: NavigateAction;
  details?: string;
  affectedItems?: AffectedItem[];
  diagnostics?: HealthDiagnostic[];
  dataHash: string;
  timestamp: string;
}

/**
 * Aggregated health status.
 * Note: issueCounts is a partial map - missing keys mean 0 count.
 */
export interface HealthStatus {
  overallSeverity: HealthSeverity;
  issueCounts: Partial<Record<HealthSeverity, number>>;
  issues: HealthIssue[];
  checkedAt: string;
  isStale: boolean;
  /** Dismissed issues whose data hasn't changed; not in `issues` or `issueCounts`. */
  dismissedIssues: HealthIssue[];
}

/**
 * Health center configuration.
 */
export interface HealthConfig {
  stalePriceWarningDays: number;
  stalePriceErrorDays: number;
  criticalMvThresholdPercent: number;
  enabled: boolean;
}

// ============================================================================
// Snapshot Info Types
// ============================================================================

/**
 * Information about a manual/imported snapshot for UI display
 */
export interface SnapshotInfo {
  /** Snapshot ID */
  id: string;
  /** Stored snapshot date (normally YYYY-MM-DD; raw when malformed) */
  snapshotDate: string;
  /** Whether the stored snapshot date is a valid YYYY-MM-DD date */
  isDateValid: boolean;
  /** Source of the snapshot (MANUAL_ENTRY, CSV_IMPORT, BROKER_IMPORTED) */
  source: string;
  /** Number of positions in this snapshot */
  positionCount: number;
  /** Number of cash currencies in this snapshot */
  cashCurrencyCount: number;
  /** Total cash converted to account currency */
  cashTotalAccountCurrency: string;
}

// ============================================================================
// Holdings CSV Import Types
// ============================================================================

/**
 * A single position in a holdings snapshot for CSV import
 */
export interface HoldingsPositionInput {
  /** Symbol from CSV (e.g., "AAPL", "GOOGL") */
  symbol: string;
  /** Quantity held as string to preserve precision */
  quantity: string;
  /** Optional average cost per unit */
  avgCost?: string;
  /** Currency for this position */
  currency: string;
  /** Exchange MIC code (e.g., "XNAS", "XTSE") resolved during check step */
  exchangeMic?: string;
  /** Quote currency resolved during asset review/search (e.g., GBp). */
  quoteCcy?: string;
  /** Instrument type resolved during asset review/search (e.g., EQUITY, CRYPTO). */
  instrumentType?: string;
  /** Quote mode selected during asset review (MARKET or MANUAL). */
  quoteMode?: string;
  /** Market data provider that resolved this position, if selected. */
  providerId?: string;
  /** Provider-native symbol/code selected by search/import. */
  providerSymbol?: string;
  /** Resolved asset ID from asset review step */
  assetId?: string;
}

/**
 * A single snapshot from CSV import (one date's worth of holdings)
 */
export interface HoldingsSnapshotInput {
  /** The date of this snapshot (YYYY-MM-DD) */
  date: string;
  /** Securities held on this date */
  positions: HoldingsPositionInput[];
  /** Cash balances by currency (e.g., {"USD": "10000", "EUR": "5000"}) */
  cashBalances: Record<string, string>;
}

/**
 * Result of importing holdings CSV
 */
export interface ImportHoldingsCsvResult {
  /** Number of snapshots successfully imported */
  snapshotsImported: number;
  /** Number of snapshots that failed to import */
  snapshotsFailed: number;
  /** Error messages for failed snapshots */
  errors: string[];
}

/**
 * Result of checking a single symbol during holdings import
 */
export interface SymbolCheckResult {
  symbol: string;
  found: boolean;
  assetName?: string;
  assetId?: string;
  currency?: string;
  exchangeMic?: string;
}

/**
 * Result of checking holdings import data before committing
 */
export interface CheckHoldingsImportResult {
  /** Dates that already have snapshots in the DB (will be overwritten) */
  existingDates: string[];
  /** Per-unique-symbol lookup results */
  symbols: SymbolCheckResult[];
  /** Validation errors found in the import data */
  validationErrors: string[];
  /** Snapshot dates whose complete groups passed validation */
  validSnapshotDates: string[];
  /** Snapshot dates whose complete groups failed validation */
  invalidSnapshotDates: string[];
}

// ─── Planning DTOs (backend-computed overviews) ──────────────────

export interface TaxBucketBalances {
  taxable: number;
  taxDeferred: number;
  taxFree: number;
}

export interface RetirementOverview {
  analysisMode: string;
  status: string;
  successStatus: string;
  desiredFireAge: number;
  fiAge: number | null;
  retirementStartAge: number | null;
  retirementStartReason?: "funded" | "target_age_forced" | null;
  fundedAtGoalAge: boolean;
  eventuallyReachesFi: boolean;
  fundedAtRetirementStart: boolean;
  portfolioNow: number;
  portfolioAtRetirementStart: number;
  netFireTarget: number;
  grossFireTarget: number;
  portfolioAtGoalAge: number;
  requiredCapitalReachable: boolean;
  requiredCapitalAtGoalAge: number;
  leanRequiredCapitalAtGoalAge?: number | null;
  fatRequiredCapitalAtGoalAge?: number | null;
  /** What active savings goals plan to add each month, from their own plans. */
  savingsGoalsMonthlyContribution?: number;
  shortfallAtGoalAge: number;
  surplusAtGoalAge: number;
  fundedThroughAge: number | null;
  failureAge: number | null;
  spendingShortfallAge: number | null;
  /** The first saving year that left a confirmed one-time bill unpaid. */
  savingShortfallAge?: number | null;
  incomeStreamExhaustion?: IncomeStreamExhaustion[];
  requiredAdditionalMonthlyContribution: number;
  suggestedGoalAgeIfUnchanged: number | null;
  sustainableMonthlySpending?: number | null;
  coastAmountToday: number;
  coastReached: boolean;
  /** Today's portfolio already covers retiring now. */
  fiReached: boolean;
  progress: number;
  taxBucketBalances: TaxBucketBalances;
  budgetBreakdown: BudgetBreakdown;
  targetReconciliation: TargetReconciliation;
  trajectory: RetirementTrajectoryPoint[];
}

/** A drawdown fund that runs out, and the age its balance reaches zero. */
export interface IncomeStreamExhaustion {
  streamId: string;
  label: string;
  exhaustedAge: number;
}

export interface RetirementTrajectoryPoint {
  age: number;
  year: number;
  phase: string;
  portfolioStart: number;
  annualContribution: number;
  annualIncome: number;
  annualExpenses: number;
  netWithdrawalFromPortfolio: number;
  portfolioEnd: number;
  requiredCapital: number | null;
  pensionAssets: number;
  annualTaxes?: number;
  grossWithdrawal?: number;
  plannedExpenses?: number;
  fundedExpenses?: number;
  annualShortfall?: number;
  /**
   * What each stream paying this year pays, in plan order. In retirement it adds up
   * to `annualIncome`. Before retirement the plan counts only funds in drawdown and
   * confirmed receipts among these; the rest is what retiring that year would bring.
   */
  incomeByStream?: RetirementStreamPayment[];
}

export interface RetirementStreamPayment {
  streamId: string;
  amount: number;
}

/**
 * The changes a comparison may make to the saved retirement plan. The backend refuses
 * any other field.
 */
export interface RetirementProposal {
  /** The age to retire at, or to want to in FIRE mode. */
  retirementAge?: number;
  /** Ordinary monthly saving. Contributions to pension funds stay as saved. */
  monthlyContribution?: number;
  /** Recurring spending as a share of what is saved. One-time bills stay as entered. */
  recurringSpendingFactor?: number;
}

/** A reviewed proposal to save, with what its comparison was worked out from. */
export interface ApplyRetirementProposal {
  proposal: RetirementProposal;
  planVersion: number;
  portfolioNow: number;
  taxBucketBalances: RetirementOverview["taxBucketBalances"];
}

/** How a plan comes out across a set of market paths. The counts are paths. */
export interface MarketRiskSummary {
  paths: number;
  onTime: number;
  delayed: number;
  neverStarted: number;
  paidInFull: number;
  withUnpaid: number;
  typicalFirstUnpaidAge?: number | null;
  typicalUnpaidYears?: number | null;
  typicalUnpaidToday?: number | null;
  unpaidPath?: number | null;
  closeToday: { p10: number; p25: number; p50: number; p75: number; p90: number };
}

/** A saved plan and a proposal on the same market paths. */
export interface PairedMarketRisk {
  saved: MarketRiskSummary;
  proposal: MarketRiskSummary;
  gained: number;
  lost: number;
}

/** One year of one market path, in today's money at the path's own prices. */
export interface MarketPathYear {
  age: number;
  retired: boolean;
  annualReturn: number;
  annualInflation: number;
  openingToday: number;
  plannedSpendingToday: number;
  unpaidToday: number;
  closeToday: number;
}

export interface PairedMarketPath {
  saved: MarketPathYear[];
  proposal: MarketPathYear[];
}

/** The saved plan and a proposal, from one plan revision and one set of account values. */
export interface RetirementComparison {
  saved: RetirementOverview;
  proposal: RetirementOverview;
  planVersion: number;
}

export interface BudgetBreakdown {
  totalMonthlyBudget: number;
  monthlyPortfolioWithdrawal: number;
  incomeStreams: BudgetStreamItem[];
  effectiveTaxRate?: number;
}

export interface BudgetStreamItem {
  streamId: string;
  label: string;
  monthlyAmount: number;
  percentageOfBudget: number;
}

export interface TargetReconciliation {
  targetAge: number;
  requiredCapitalReachable: boolean;
  inflationFactorToTarget: number;
  plannedAnnualExpensesTodayValue: number;
  plannedAnnualExpensesNominal: number;
  annualIncomeTodayValue: number;
  annualIncomeNominal: number;
  netAnnualSpendingGapTodayValue: number;
  netAnnualSpendingGapNominal: number;
  grossAnnualPortfolioWithdrawalTodayValue: number;
  grossAnnualPortfolioWithdrawalNominal: number;
  estimatedAnnualTaxesTodayValue: number;
  estimatedAnnualTaxesNominal: number;
  requiredCapitalTodayValue: number;
  requiredCapitalNominal: number;
  portfolioAtTargetTodayValue: number;
  portfolioAtTargetNominal: number;
  shortfallTodayValue: number;
  shortfallNominal: number;
  preRetirementNetReturn: number;
  retirementNetReturn: number;
  annualInvestmentFeeRate: number;
}

export interface SaveUpOverviewDTO {
  currentValue: number;
  targetAmount: number;
  progress: number;
  health: GoalHealth;
  projectedValueAtTargetDate: number;
  requiredMonthlyContribution: number;
  projectedCompletionDate: string | null;
  trajectory: SaveUpTrajectoryPointDTO[];
}

export interface SaveUpPreviewInputDTO {
  currentValue: number;
  targetAmount: number;
  targetDate: string | null;
  monthlyContribution: number;
  expectedAnnualReturn: number;
}

export interface SaveUpTrajectoryPointDTO {
  /** YYYY-MM-DD: today, then each month-end, then the target date. */
  date: string;
  nominal: number;
  optimistic: number;
  pessimistic: number;
  target: number;
  /**
   * Balance needed on this date to still reach the target on time with the planned
   * contribution. Not below zero, or below `nominal` when that is negative.
   */
  needed: number;
}

export interface SaveUpProjectionPointDTO extends SaveUpTrajectoryPointDTO {
  range: [number, number];
}

// ============================================================================
// Allocation Target Types
// ============================================================================

export type TargetScopeType = "all" | "portfolio" | "account";
export type TriggerType = "manual" | "threshold";
export type RebalanceGoal = "nearest_band" | "exact_target";
export type DriftStatus = "in_band" | "underweight" | "overweight" | "not_targeted";
export type RebalanceTo = "nearest_band" | "exact_target";

export type BandType = "absolute" | "hybrid";

export interface AllocationTarget {
  id: string;
  name: string;
  scopeType: TargetScopeType;
  scopeId?: string | null;
  taxonomyId: string;
  triggerType: TriggerType;
  driftBandBps: number;
  bandType: BandType;
  relativeFactorBps: number;
  rebalanceGoal: RebalanceGoal;
  minTradeAmount: string;
  wholeSharesOnly: boolean;
  allowSells: boolean;
  maxTurnoverBps?: number | null;
  createdAt: string;
  updatedAt: string;
  archivedAt?: string | null;
}

export interface NewAllocationTarget {
  name: string;
  scopeType: TargetScopeType;
  scopeId?: string | null;
  taxonomyId: string;
  triggerType: TriggerType;
  driftBandBps: number;
  bandType?: BandType;
  relativeFactorBps?: number;
  rebalanceGoal?: RebalanceGoal;
  minTradeAmount?: string;
  wholeSharesOnly?: boolean;
  allowSells?: boolean;
  maxTurnoverBps?: number | null;
}

export interface AllocationTargetWeight {
  id: string;
  targetId: string;
  taxonomyId: string;
  categoryId: string;
  targetBps: number;
  isLocked: boolean;
  isRequired: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface NewAllocationTargetWeight {
  categoryId: string;
  targetBps: number;
  isLocked: boolean;
  isRequired: boolean;
}

export interface SaveAllocationTargetResult {
  target: AllocationTarget;
  weights: AllocationTargetWeight[];
}

export type ConstraintSubjectType = "asset" | "account" | "category";
export type ConstraintAction = "buy" | "sell" | "trade";
export type ConstraintEffect = "block" | "avoid";

export interface AllocationTargetConstraint {
  id: string;
  targetId: string;
  subjectType: ConstraintSubjectType;
  subjectId: string;
  action: ConstraintAction;
  effect: ConstraintEffect;
  reason?: string | null;
  metadataJson?: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface DriftRow {
  categoryId: string;
  categoryName: string;
  color: string;
  currentBps: number;
  targetBps: number;
  driftBps: number;
  currentValue: number;
  targetValue: number;
  valueDelta: number;
  effectiveBandBps: number;
  status: DriftStatus;
  isRequired: boolean;
  isZeroCurrent: boolean;
  isCash: boolean;
}

export interface DriftReport {
  targetId: string;
  scopeType: TargetScopeType;
  scopeId?: string | null;
  totalValue: number;
  baseCurrency: string;
  maxDriftBps: number;
  outOfBandCount: number;
  rows: DriftRow[];
  holdings?: DriftHoldingsReport | null;
  deployableCash: number;
}

export interface DriftHoldingRow {
  id: string;
  holdingId: string;
  assetId: string;
  accountId: string;
  sourceAccountIds?: string[];
  symbol: string;
  name: string;
  exchangeMic?: string | null;
  instrumentType?: string | null;
  categoryId: string;
  categoryName: string;
  categoryColor?: string | null;
  value: number;
  currentPct: number;
  targetPct?: number | null;
  driftBps?: number | null;
  isUnknownCategory: boolean;
  isCash: boolean;
}

export interface DriftHoldingsReport {
  targetId: string;
  totalValue: number;
  baseCurrency: string;
  rows: DriftHoldingRow[];
}

// ── Calculated rebalancing worksheet ─────────────────────────────────────────

export type WorksheetMode = "invest_cash" | "rebalance";
export type AllocationRule = "current_holding_proportions";
export type WorksheetDirection = "increase" | "reduce";
export type WorksheetInputMode = "amount" | "quantity";
export type UnresolvedReason = "no_recorded_security" | "no_eligible_security" | "no_usable_price";

export interface UnresolvedCategoryAmount {
  categoryId: string;
  categoryName: string;
  amount: number;
  reason: UnresolvedReason;
}

export interface AdjustmentScaling {
  /** The share of the category gaps the selected cash covers, when it covers less than all. */
  cashFactor?: number | null;
  reductionFactor?: number | null;
  increaseFactor?: number | null;
}

export interface BelowOneUnitSecurity {
  assetId: string;
  symbol: string;
  /** Signed amount it came to before the quantity was floored. */
  amount: number;
}

export interface CalculatedAdjustment {
  lineId: string;
  direction: WorksheetDirection;
  assetId: string;
  symbol: string;
  /** Null when several accounts could receive the increase and the user places it. */
  accountId?: string | null;
  /** Signed, in base currency. Negative for a reduction. */
  amount: number;
  quantity: number;
  unitPrice: number;
  isBelowMinimum: boolean;
}

export interface AccountFundingShortfall {
  accountId: string;
  required: number;
  available: number;
}

export interface CalculatedAdjustments {
  mode: WorksheetMode;
  rule: AllocationRule;
  adjustments: CalculatedAdjustment[];
  unresolved: UnresolvedCategoryAmount[];
  scaling: AdjustmentScaling;
  remainingCash: number;
  fundingShortfalls: AccountFundingShortfall[];
  /** Securities sized below one whole unit. Absent from drafts saved before it existed. */
  belowOneUnit?: BelowOneUnitSecurity[];
}

export interface WorksheetCashInput {
  trackedCashToUse: number;
  /** Hypothetical cash not recorded anywhere, keyed by the account it would arrive in. */
  externalContribution: Record<string, number>;
  /**
   * Tracked cash each selected account may spend. When present it replaces
   * `trackedCashToUse`: an account left out spends none, and each account's
   * funding is checked against its own amount.
   */
  trackedCashByAccount?: Record<string, number>;
}

export interface AllocationWorksheetLineInput {
  lineId: string;
  direction: WorksheetDirection;
  assetId: string;
  /** Omitted for an indicative portfolio preview before account placement. */
  accountId?: string;
  inputMode: WorksheetInputMode;
  value: number;
}

export type WorksheetWarningKind =
  | "stale_quote"
  | "stale_fx"
  | "partial_classification"
  | "unclassified_asset"
  | "external_contribution"
  | "below_minimum_line"
  | "turnover_exceeded"
  | "avoid_constraint"
  | "insufficient_funding"
  | "account_funding"
  | "cash_unavailable"
  | "below_one_unit";

/** The figures a warning states. Amounts are in the planning currency. */
export interface WorksheetWarningFacts {
  amount?: number;
  limit?: number;
  unitPrice?: number;
  shareBps?: number;
  limitBps?: number;
  accountId?: string;
  /** The date a dated price or rate is from. */
  asOf?: string;
  reason?: string;
}

export interface WorksheetWarning {
  id: string;
  kind: WorksheetWarningKind;
  lineId?: string | null;
  /** The core's English wording; the worksheet words the facts itself. */
  message: string;
  facts?: WorksheetWarningFacts;
  acknowledgementRequired: boolean;
}

export interface WorksheetPricingSource {
  id: string;
  sourceType: string;
  value: number;
  fromCurrency: string;
  toCurrency: string;
  timestamp: string;
  isStale: boolean;
}

export interface WorksheetCategoryExposure {
  categoryId: string;
  categoryName: string;
  weightBps: number;
  valueDelta: number;
  isUnclassified: boolean;
}

export interface AllocationWorksheetLineResult {
  lineId: string;
  direction: WorksheetDirection;
  assetId: string;
  accountId: string | null;
  symbol: string;
  name: string;
  inputMode: WorksheetInputMode;
  inputValue: number;
  quantity: number;
  unitPrice: number;
  estimatedAmount: number;
  contractMultiplier: number;
  quoteSource: WorksheetPricingSource;
  fxSource?: WorksheetPricingSource | null;
  categoryExposures: WorksheetCategoryExposure[];
}

export interface WorksheetCategoryResult {
  categoryId: string;
  categoryName: string;
  color: string;
  targetBps: number;
  currentValue: number;
  projectedValue: number;
  currentBps: number;
  projectedBps: number;
  currentDifferenceBps: number;
  projectedDifferenceBps: number;
  isCash: boolean;
  isUnclassified: boolean;
}

export interface WorksheetSourceRecord {
  sourceType: string;
  id: string;
  version: string;
  details: string;
}

/** Where one account stands once the worksheet is applied. A negative `remaining` is funding the account needs. */
export interface WorksheetAccountFunding {
  accountId: string;
  availableCash: number;
  externalCash: number;
  reductionProceeds: number;
  increases: number;
  remaining: number;
}

export interface AllocationWorksheetResult {
  targetId: string;
  targetName: string;
  baseCurrency: string;
  calculatedAt: string;
  sourceFingerprint: string;
  resolvedAccountIds: string[];
  observedTrackedCash: number;
  /** What each selected account records, before any amount set for it. */
  recordedCashByAccount: Record<string, number>;
  trackedCashToUse: number;
  externalContribution: number;
  increaseTotal: number;
  reductionTotal: number;
  cashRemaining: number;
  maxDifferenceBpsBefore: number;
  maxDifferenceBpsAfter: number;
  lines: AllocationWorksheetLineResult[];
  categories: WorksheetCategoryResult[];
  accountFunding: WorksheetAccountFunding[];
  warnings: WorksheetWarning[];
  sourceRecords: WorksheetSourceRecord[];
}
