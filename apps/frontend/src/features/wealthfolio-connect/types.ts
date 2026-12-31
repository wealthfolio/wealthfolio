// Wealthfolio Connect Types
// =========================

// ─────────────────────────────────────────────────────────────────────────────
// Broker Sync Types
// ─────────────────────────────────────────────────────────────────────────────

export interface SyncConnectionsResponse {
  synced: number;
  platforms_created: number;
  platforms_updated: number;
}

export interface SyncAccountsResponse {
  synced: number;
  created: number;
  updated: number;
  skipped: number;
  pendingRelinks?: PendingBrokerRelink[];
}

export type BrokerRelinkMatchConfidence = "low" | "medium" | "high";

export type BrokerRelinkMatchReason =
  | "institution_account_id"
  | "institution_and_number"
  | "disconnected_institution_and_type";

export interface BrokerRelinkCandidate {
  localAccountId: string;
  localAccountName: string;
  accountType: string;
  currency: string;
  trackingMode: "TRANSACTIONS" | "HOLDINGS" | "NOT_SET";
  platformId: string | null;
  accountNumber: string | null;
  isArchived: boolean;
  isCurrentlyConnected: boolean;
  previousProviderAccountId: string | null;
  confidence: BrokerRelinkMatchConfidence;
  reason: BrokerRelinkMatchReason;
}

export interface PendingBrokerRelink {
  providerAccountId: string;
  institutionAccountId: string | null;
  brokerageAuthorization: string | null;
  name: string;
  accountType: string;
  rawType: string | null;
  currency: string;
  institutionName: string | null;
  platformId: string | null;
  accountNumber: string | null;
  isPaper: boolean;
  candidates: BrokerRelinkCandidate[];
  recommendedAccountId: string | null;
}

export type BrokerRelinkAction = "link_existing" | "create_new" | "skip";

export interface PreviewBrokerRelinkRequest {
  providerAccountId: string;
  targetAccountId: string;
  startDate?: string;
}

export interface ReconcileAmbiguousPreview {
  incomingSourceRecordId: string;
  candidateActivityId: string;
  activityType: string;
  activityDate: string;
  currency: string;
  amount: string | null;
  quantity: string | null;
  reason: string;
}

export interface BrokerRelinkPreview {
  providerAccountId: string;
  targetAccountId: string;
  targetAccountName: string;
  trackingMode: "TRANSACTIONS" | "HOLDINGS" | "NOT_SET";
  providerReady: boolean;
  readinessMessage: string | null;
  isArchivedTarget: boolean;
  replacesActiveConnection: boolean;
  fetchedActivitiesCount: number;
  matchedExistingCount: number;
  newActivitiesCount: number;
  ambiguousDuplicatesCount: number;
  preservedUserEditsCount: number;
  retainedOlderHistoryCount: number;
  coverageGapWarning: string | null;
  ambiguousSamples: ReconcileAmbiguousPreview[];
}

export interface ResolveBrokerRelinkRequest {
  providerAccountId: string;
  action: BrokerRelinkAction;
  targetAccountId?: string;
  reactivateIfArchived?: boolean;
  replaceExistingBinding?: boolean;
  startDate?: string;
  syncAfterResolve?: boolean;
}

export interface BrokerAccountReconcileSummary {
  providerReady: boolean;
  fetched: number;
  matchedExisting: number;
  newInserted: number;
  ambiguousStaged: number;
  preservedUserEdits: number;
  holdingsUpdated: boolean;
  warning: string | null;
}

export interface ResolveBrokerRelinkResponse {
  action: BrokerRelinkAction;
  providerAccountId: string;
  localAccountId: string | null;
  reconciliation: BrokerAccountReconcileSummary | null;
}

export type AmbiguousRelinkActivityResolution = "keep_both" | "discard_duplicate";

export interface ResolveAmbiguousRelinkActivityRequest {
  activityId: string;
  resolution: AmbiguousRelinkActivityResolution;
}

export interface SyncActivitiesResponse {
  accounts_synced: number;
  activities_upserted: number;
  assets_inserted: number;
  accounts_failed: number;
  accounts_warned?: number;
}

export interface SyncResult {
  success: boolean;
  message: string;
  connectionsSynced: SyncConnectionsResponse | null;
  accountsSynced: SyncAccountsResponse | null;
  activitiesSynced: SyncActivitiesResponse | null;
}

export interface BrokerConnectionBrokerage {
  id?: string;
  slug?: string;
  name?: string;
  display_name?: string;
  aws_s3_logo_url?: string;
  aws_s3_square_logo_url?: string;
}

export interface BrokerConnection {
  id: string;
  brokerage?: BrokerConnectionBrokerage;
  disabled?: boolean;
  disabled_date?: string;
  updated_at?: string;
  status?: string;
  name?: string;
  /** What the cloud knows this brokerage cannot provide, as short phrases. */
  known_limitations?: string[];
}

// ─────────────────────────────────────────────────────────────────────────────
// Broker Account Types (from cloud API)
// ─────────────────────────────────────────────────────────────────────────────

export interface BrokerAccountOwner {
  user_id?: string;
  full_name?: string;
  email?: string;
  avatar_url?: string;
  is_own_account: boolean;
}

export interface BrokerAccountSyncStatusDetail {
  initial_sync_completed?: boolean;
  last_successful_sync?: string;
  first_transaction_date?: string;
}

export interface BrokerAccountSyncStatus {
  transactions?: BrokerAccountSyncStatusDetail;
  holdings?: BrokerAccountSyncStatusDetail;
}

export interface BrokerAccountBalance {
  total?: {
    amount: number;
    currency: string;
  };
}

export interface BrokerAccount {
  id?: string;
  institution_account_id?: string;
  name?: string;
  number?: string;
  institution_name?: string;
  balance?: BrokerAccountBalance;
  meta?: Record<string, unknown>;
  owner?: BrokerAccountOwner;
  brokerage_authorization?: string;
  created_date?: string;
  sync_status?: BrokerAccountSyncStatus;
  status?: string;
  raw_type?: string;
  is_paper: boolean;
  sync_enabled: boolean;
  shared_with_household: boolean;
}

// ─────────────────────────────────────────────────────────────────────────────
// Subscription Plans Types
// ─────────────────────────────────────────────────────────────────────────────

export type PlanId = "basic" | "essentials" | "duo" | "plus";
export type BillingPeriod = "monthly" | "yearly";

export interface PlanPricing {
  monthly: number;
  yearly: number;
  yearlyPerMonth?: number;
}

export interface PlanLimits {
  householdSize: number;
  institutionConnections: number | "unlimited";
  devices: number;
}

export interface SubscriptionPlan {
  id: PlanId;
  name: string;
  tagline?: string;
  description: string;
  pricing: PlanPricing;
  limits: PlanLimits;
  features: string[];
  featuresExtended?: string[];
  isAvailable: boolean;
  isComingSoon: boolean;
  badge?: string;
  yearlyDiscountPercent?: number;
}

export interface PlansResponse {
  plans: SubscriptionPlan[];
}

// ─────────────────────────────────────────────────────────────────────────────
// User Info Types
// ─────────────────────────────────────────────────────────────────────────────

export interface UserTeam {
  id: string;
  name: string;
  logo_url: string | null;
  plan: string | null;
  subscription_status: string | null;
  subscription_current_period_end: string | null;
  subscription_cancel_at_period_end: boolean | null;
  canceled_at: string | null;
  country_code: string | null;
  created_at: string | null;
}

export type DateFormat = "dd/MM/yyyy" | "MM/dd/yyyy" | "yyyy-MM-dd" | "dd.MM.yyyy";

export interface UserInfo {
  id: string;
  full_name: string | null;
  email: string | null;
  avatar_url: string | null;
  locale: string | null;
  week_starts_on_monday: boolean | null;
  timezone: string | null;
  timezone_auto_sync: boolean | null;
  time_format: number | null;
  date_format: DateFormat | null;
  team_id: string | null;
  team_role: string | null;
  team: UserTeam | null;
}

// ─────────────────────────────────────────────────────────────────────────────
// Broker Sync State Types
// ─────────────────────────────────────────────────────────────────────────────

export type SyncStatus = "IDLE" | "RUNNING" | "NEEDS_REVIEW" | "FAILED";

export interface BrokerSyncState {
  accountId: string;
  provider: string;
  checkpointJson: unknown;
  lastAttemptedAt: string | null;
  lastSuccessfulAt: string | null;
  lastError: string | null;
  lastRunId: string | null;
  syncStatus: SyncStatus;
  createdAt: string;
  updatedAt: string;
}

// ─────────────────────────────────────────────────────────────────────────────
// Import Run Types
// ─────────────────────────────────────────────────────────────────────────────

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
  assetsCreated?: number;
}

export interface ImportRun {
  id: string;
  accountId: string;
  sourceSystem: string;
  runType: ImportRunType;
  mode: ImportRunMode;
  status: ImportRunStatus;
  startedAt: string;
  finishedAt: string | null;
  reviewMode: ReviewMode;
  appliedAt: string | null;
  checkpointIn: unknown;
  checkpointOut: unknown;
  summary: ImportRunSummary | null;
  warnings: string[] | null;
  error: string | null;
  createdAt: string;
  updatedAt: string;
}

// ─────────────────────────────────────────────────────────────────────────────
// Device-Authorized Brokerage v2 Readiness & Management Types
// ─────────────────────────────────────────────────────────────────────────────

export type BrokerDeletionStatus = "none" | "pending" | "requested" | "confirmed" | "failed";

export interface BrokerStatusDevice {
  trusted: boolean;
  signing_key_bound: boolean;
  signing_key_id: string | null;
  trusted_key_version: number | null;
}

export interface DestructiveResetConfirmation {
  expected_vault_id: string;
  expected_root_epoch: number;
  expected_vault_revision: number;
}

export interface BrokerageStatusResponse {
  connect_in: "app" | "website";
  vault_schema_version: number;
  vault_v2_enabled: boolean;
  vault_v2_required: boolean;
  upgrade_eligible: boolean;
  current_root_epoch: number;
  e2ee_enabled: boolean;
  trusted_device_count: number;
  broker_plan_active: boolean;
  active_connection_count: number;
  deletion_status: BrokerDeletionStatus;
  recent_auth_valid: boolean;
  device: BrokerStatusDevice | null;
  destructive_reset_confirmation: DestructiveResetConfirmation | null;
}

/**
 * What to show and allow for brokerages, decided by Rust (`broker/ui_state.rs`). Screens
 * display this and never work it out again from `status`.
 */
export interface BrokerUiState {
  managedIn: "app" | "website" | "unknown";
  /** What "Connect broker" does. Applies when `managedIn` is "app". */
  connectAction:
    | "open_portal"
    | "set_up_trust"
    | "sign_in_again"
    | "pair_again"
    | "reset"
    | "blocked";
  /** Reconnect, disconnect and per-account sync. Applies when `managedIn` is "app". */
  canManageConnections: boolean;
  message:
    | "none"
    | "status_unavailable"
    | "disconnecting"
    | "disconnect_failed"
    | "upgrade"
    | "sign_in_to_upgrade"
    | "set_up_trust"
    | "signing_key_missing"
    | "device_revoked"
    | "key_outdated";
  messageRequired: boolean;
  launchPrompt: "none" | "optional" | "required";
  needsAttention: boolean;
}

export interface BrokerReadinessResponse {
  uiState: BrokerUiState;
  status: BrokerageStatusResponse | null;
  hasLocalDeviceTrust: boolean;
  hasStagedTrustReset: boolean;
  silentUpgradeCompleted: boolean;
  promotedResetEpoch?: number;
}

export interface UpgradeVaultResponse {
  status: string;
  root_epoch: number;
  revision: number;
}

export interface CreateBrokerPortalRequest {
  brokerSlug?: string;
  reconnectAuthorizationId?: string;
  darkMode?: boolean;
  redirectUrl?: string;
  provider?: string;
}

export interface CreateBrokerPortalResponse {
  redirectUrl: string;
  sessionId?: string | null;
}

export interface RemoveBrokerConnectionResponse {
  success: boolean;
  authorizationId: string;
}

export interface UpdateAccountPreferencesResponse {
  accountId: string;
  authorizationId: string;
  syncEnabled: boolean;
}

export interface EmergencyDisconnectResponse {
  success: boolean;
  deletionStatus: BrokerDeletionStatus;
}

export interface DeviceTrustResetResponse {
  success: boolean;
  keyVersion: number;
  resetAt?: string | null;
  signingKeyId?: string | null;
  brokerDeletionStatus?: BrokerDeletionStatus | null;
}

export interface DestructiveTrustResetRequest {
  expectedVaultId: string;
  expectedRootEpoch: number;
  expectedVaultRevision: number;
  reason?: string;
  operationId?: string;
}

// ─────────────────────────────────────────────────────────────────────────────
// Aggregated Sync Status (for navigation icon)
// ─────────────────────────────────────────────────────────────────────────────

export type AggregatedSyncStatus =
  | "restoring"
  | "unavailable"
  | "not_connected"
  | "subscription_required"
  | "idle"
  | "running"
  | "needs_review"
  | "failed";
