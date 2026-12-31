// Shared types for adapters

/**
 * Runtime environment constants
 */
export const RunEnvs = {
  DESKTOP: "desktop",
  WEB: "web",
} as const;

/**
 * Runtime environment type - either desktop (Tauri) or web
 */
export type RunEnv = (typeof RunEnvs)[keyof typeof RunEnvs];

/**
 * Callback function for event handling
 */
export type EventCallback<T> = (event: { event: string; payload: T; id: number }) => void;

/**
 * Function to unsubscribe from an event
 */
export type UnlistenFn = () => Promise<void>;

// Native navigation: what the iOS app's UIKit tab bar, list sheets and pull to refresh
// are told. Colours are
// #rrggbbaa, icons base64 PNGs at 3x. The Swift side decodes the same shapes, in
// apps/tauri/plugins/native-navigation/ios/Sources/CommandArguments.swift.

export interface NativeTab {
  id: string;
  /** Read by VoiceOver: the bar shows icons only. */
  title: string;
  /** Drawn black, for the bar to tint; null for a placeholder. */
  icon: string | null;
  /** Opens something over the page, so a tap doesn't leave it selected. */
  isAction: boolean;
}

export interface NativeTabBarConfig {
  tabs: NativeTab[];
  selectedId: string | null;
  rtl: boolean;
  dark: boolean;
  /** The colour of the icons. */
  tint: string;
}

export interface NativeTabBarHandlers {
  onSelected: (id: string) => void;
  /** The bar's height in CSS pixels changed, for example on rotation. */
  onHeightChanged: (height: number) => void;
}

export interface NativePull {
  /** Where the touch went down, in the viewport. */
  x: number;
  y: number;
  /**
   * The top of the space that the pull opens, in the viewport: below what stays in place
   * above it, such as a header.
   */
  top: number;
  dark: boolean;
  /** Read by VoiceOver when the refresh starts. */
  label: string;
  /** Whether to vibrate once the page is pulled far enough. */
  vibrates: boolean;
}

export interface NativeSheetRow {
  id: string;
  title: string;
  subtitle?: string;
  /** The row's icon among the content's `icons`. */
  iconKey?: string;
  /** The icon keeps its own colours, in a circle; others are tinted with the text. */
  isAvatar: boolean;
  /** A dot on the icon. */
  badge?: "warning" | "error";
  /** The current destination. */
  isActive: boolean;
  isDisabled: boolean;
  /** Replaces the title and subtitle for VoiceOver. */
  accessibilityLabel?: string;
}

export interface NativeSheetContent {
  sections: { title?: string; rows: NativeSheetRow[] }[];
  /** Icons by key, so that rows with the same icon share one image. */
  icons: Record<string, string>;
}

export interface NativeSheetConfig {
  /** Names the sheet in later calls. */
  sheetId: string;
  title: string;
  closeLabel: string;
  content: NativeSheetContent;
  /** Adds a search field; `emptyText` shows when no row is left. */
  search?: { placeholder: string; emptyText: string };
  /** A chevron at the end of each row, for rows that open a page. */
  showsChevrons: boolean;
  rtl: boolean;
  dark: boolean;
  /** The app's text size, as a multiple of the default. */
  textScale: number;
  /** The style of the app's font, which the sheet shows in the system's own fonts. */
  fontStyle: "sans" | "serif" | "mono";
  colors: {
    text: string;
    mutedText: string;
    background: string;
    activeText: string;
    separator: string;
    warning: string;
    error: string;
  };
}

export interface NativeSheetHandlers {
  /** A row was tapped; the sheet closes itself. */
  onRowSelected: (id: string) => void;
  onSearchChanged: (text: string) => void;
  /** The sheet is gone, however it was closed. */
  onDismissed: () => void;
}

/**
 * Logger interface with standard logging methods
 */
export interface Logger {
  error: (...args: unknown[]) => void;
  warn: (...args: unknown[]) => void;
  info: (...args: unknown[]) => void;
  debug: (...args: unknown[]) => void;
  trace: (...args: unknown[]) => void;
}

export interface DataExportResult {
  status: "saved" | "empty" | "canceled";
  filename?: string;
}

export type PostLoginBootstrapStatus = "started" | "skipped";

export type PostLoginBootstrapReason =
  | "feature_disabled"
  | "not_entitled"
  | "no_connections"
  | "already_running"
  | "error"
  | "not_enrolled"
  | "not_enabled"
  | "not_ready";

export interface PostLoginBootstrapSyncResult {
  status: PostLoginBootstrapStatus;
  reason?: PostLoginBootstrapReason;
}

export interface PostLoginBootstrapResult {
  brokerSync: PostLoginBootstrapSyncResult;
  deviceSync: PostLoginBootstrapSyncResult;
}

// Addon types from SDK, re-exported with Tauri serialization adjustments
import type {
  AddonInstallResult,
  AddonManifest,
  AddonUpdateCheckResult,
  AddonUpdateInfo,
  AddonValidationResult,
  AddonFile as BaseAddonFile,
  AddonAsset as BaseAddonAsset,
  FunctionPermission,
  Permission,
} from "@wealthfolio/addon-sdk";

// Tauri-specific types with camelCase serialization to match Rust
export interface AddonFile extends Omit<BaseAddonFile, "is_main"> {
  isMain: boolean;
}

export interface AddonAsset extends BaseAddonAsset {
  /** Internal add-on-scoped broker identifier. */
  id: string;
}

// Re-export SDK types directly
export type {
  AddonInstallResult,
  AddonManifest,
  AddonUpdateCheckResult,
  AddonUpdateInfo,
  AddonValidationResult,
  FunctionPermission,
  Permission,
};

/** Parsed provider callback of an addon sign-in redirect. */
export interface AddonRedirectFlowResult {
  code?: string;
  state: string;
  error?: string;
  errorDescription?: string;
}

export type AddonRedirectFlowStatus =
  | { status: "pending" }
  | { status: "completed"; result: AddonRedirectFlowResult };

export interface ExtractedAddon {
  metadata: AddonManifest;
  files: AddonFile[];
  assets: AddonAsset[];
}

export interface InstalledAddon {
  metadata: AddonManifest;
  /** File path where the addon is stored (Tauri-specific) */
  filePath: string;
  /** Whether this is a ZIP-based addon (Tauri-specific) */
  isZipAddon: boolean;
}

export interface AddonNetworkRequest {
  url: string;
  method?: "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD";
  headers?: Record<string, string>;
  body?: string;
  auth?: AddonNetworkAuth;
  /**
   * HTTP timeout through response-body completion, excluding the preceding DNS lookup.
   * Positive integer seconds; defaults to 10 and is capped server-side at 120.
   */
  timeoutSecs?: number;
}

export interface AddonNetworkResponse {
  status: number;
  headers: Record<string, string>;
  body: string;
}

export interface AddonNetworkAuth {
  type: "bearer" | "basic";
  secretKey: string;
}

// Provider capabilities from backend
export interface ProviderCapabilities {
  instruments: string;
  coverage: string;
  features: string[];
}

// Interface matching the backend struct
export interface MarketDataProviderSetting {
  id: string;
  name: string;
  description: string | null;
  url: string | null;
  priority: number;
  enabled: boolean;
  logoFilename: string | null;
  capabilities: ProviderCapabilities | null;
  providerType?: string;
  requiresApiKey: boolean;
  hasApiKey: boolean;
  assetCount: number;
  errorCount: number;
  lastSyncedAt: string | null;
  lastSyncError: string | null;
  uniqueErrors: string[];
}

// ============================================================================
// Shared Request/Response Types
// ============================================================================

/**
 * Request for fetching import runs with pagination and filtering.
 */
export interface ImportRunsRequest {
  runType?: string;
  limit?: number;
  offset?: number;
}

/**
 * Request for updating thread title or pinned status.
 */
export interface UpdateThreadRequest {
  id: string;
  title?: string;
  isPinned?: boolean;
}

/**
 * Request to update a tool result with additional data.
 */
export interface UpdateToolResultRequest {
  threadId: string;
  toolCallId: string;
  resultPatch: Record<string, unknown>;
}

/**
 * Application info including version and paths.
 */
export interface AppInfo {
  version: string;
  dbPath: string;
  logsDir: string;
}

/**
 * Result from checking for application updates.
 */
export interface UpdateCheckResult {
  updateAvailable: boolean;
  latestVersion: string;
  notes?: string;
  pubDate?: string;
  downloadUrl?: string;
}

/**
 * Payload for update check requests.
 */
export interface UpdateCheckPayload {
  currentVersion: string;
}

/**
 * Platform information for the current runtime environment.
 */
export interface PlatformCapabilities {
  connect_sync: boolean;
  device_sync: boolean;
  cloud_sync: boolean;
}

export interface PlatformInfo {
  os: string;
  arch?: string;
  is_mobile: boolean;
  is_desktop: boolean;
  is_tauri?: boolean;
  capabilities?: PlatformCapabilities;
}

// ============================================================================
// Device Sync Types
// ============================================================================

import type { DeviceSyncState, TrustedDeviceSummary } from "@/features/devices-sync/types";

/**
 * Result from get_device_sync_state command.
 */
export interface BackendSyncStateResult {
  state: DeviceSyncState;
  deviceId: string | null;
  deviceName: string | null;
  keyVersion: number | null;
  serverKeyVersion: number | null;
  isTrusted: boolean;
  trustedDevices: TrustedDeviceSummary[];
}

/**
 * Result from enable_device_sync command.
 */
export interface BackendEnableSyncResult {
  deviceId: string;
  state: DeviceSyncState;
  keyVersion: number | null;
  serverKeyVersion: number | null;
  needsPairing: boolean;
  trustedDevices: TrustedDeviceSummary[];
}

/**
 * Result from sync_engine_status command.
 */
export interface BackendSyncEngineStatusResult {
  cursor: number;
  lastPushAt: string | null;
  lastPullAt: string | null;
  lastError: string | null;
  consecutiveFailures: number;
  nextRetryAt: string | null;
  lastCycleStatus: string | null;
  lastCycleDurationMs: number | null;
  backgroundRunning: boolean;
  bootstrapRequired: boolean;
  busy?: boolean;
  lastSuccessfulCheckAt?: string | null;
  waitingToSend?: number;
  unresolvedOutgoing?: number;
  updateNeeded?: boolean;
  paused?: boolean;
  portfolioSyncEnabled?: boolean;
}

export interface BackendSyncUnresolvedActionResult {
  outgoingRetried: number;
}

export interface BackendSyncCycleReportEntry {
  finishedAt: string;
  status: string;
  pushedCount: number;
  pulledCount: number;
  cursor: number;
  durationMs: number;
}

export interface BackendSyncDiagnosticReport {
  generatedAt: string;
  appVersion: string;
  os: string;
  syncSchemaVersion: number;
  deviceIdPrefix: string | null;
  paused: boolean;
  portfolioSyncEnabled?: boolean;
  busy: boolean;
  backgroundRunning: boolean;
  bootstrapRequired: boolean;
  cursor: number;
  waitingToSend: number;
  unresolvedOutgoing: number;
  updateNeeded: boolean;
  consecutiveFailures: number;
  lastCycleStatus: string | null;
  lastSuccessfulCheckAt: string | null;
  lastPushAt: string | null;
  lastPullAt: string | null;
  nextRetryAt: string | null;
  recentCycles: BackendSyncCycleReportEntry[];
}

export interface BackendSyncPairingSourceStatusResult {
  status: "ready" | "restore_required";
  message: string;
  localCursor: number;
  serverCursor: number;
}

export type BackendRestorePhase =
  | "transferring"
  | "waiting_for_snapshot"
  | "awaiting_consent"
  | "awaiting_source_confirmation"
  | "backing_up"
  | "replacing"
  | "ready"
  | "failed"
  | "cancelled";

export type BackendRestoreErrorCode =
  | "SUBSCRIPTION_REQUIRED"
  | "DEVICE_NOT_READY"
  | "SNAPSHOT_WAIT_TIMED_OUT"
  | "SNAPSHOT_UNAVAILABLE"
  | "SNAPSHOT_SCHEMA_NEWER"
  | "SNAPSHOT_SCHEMA_OLDER"
  | "SNAPSHOT_INVALID"
  | "TRANSFER_FAILED"
  | "BACKUP_FAILED"
  | "RESTORE_FAILED";

/** What retrying a failed restore does; replacement always needs new consent. */
export type BackendRestoreRetry = "transfer" | "consent" | "new_attempt";

/** Explicit user approval intent for a restore operation. */
export type BackendRestoreApproval =
  | { kind: "replace_local"; backup: boolean }
  | { kind: "upload_local_source" };

export type BackendRestoreReason = "first_setup" | "recovery";

/**
 * The profile's single restore operation, owned by the backend runtime.
 * Pairing, recurring sync and manual retries all read and drive this state.
 */
export interface BackendRestoreOperation {
  operationId: string;
  /** Increases with every change; newer state wins across tabs and windows. */
  revision: number;
  phase: BackendRestorePhase;
  /** Whether this operation started as first-time setup or recovery. */
  reason?: BackendRestoreReason | null;
  snapshot: {
    snapshotId: string;
    oplogSeq: number;
    createdAt: string;
    isEmpty?: boolean | null;
  } | null;
  error: { code: BackendRestoreErrorCode; message: string; retry: BackendRestoreRetry } | null;
  /** The restore committed. */
  replaced: boolean;
  /** Whether this device's local synced portfolio is empty when confirming initial source upload. */
  localIsEmpty?: boolean | null;
}

/**
 * Result from sync_trigger_cycle command.
 */
export interface BackendSyncCycleResult {
  status: string;
  lockVersion: number;
  pushedCount: number;
  pulledCount: number;
  cursor: number;
  needsBootstrap: boolean;
  bootstrapSnapshotId: string | null;
  bootstrapSnapshotSeq: number | null;
  deadLetterCount: number;
}

export interface BackendSyncBackgroundEngineResult {
  status: string;
  message: string;
}

export interface BackendSyncSnapshotUploadResult {
  status: string;
  snapshotId: string | null;
  oplogSeq: number | null;
  message: string;
}

// ============================================================================
// Agent Access (MCP server + personal access tokens)
// ============================================================================

/** Embedded MCP server status (desktop only). */
export interface McpServerStatus {
  enabled: boolean;
  autoStart: boolean;
  auditEnabled: boolean;
  running: boolean;
  port: number | null;
  startedAt: string | null;
}

/** Agent access status for the web server's `/mcp` endpoint. */
export interface AgentAccessStatus {
  mcpEnabled: boolean;
  auditEnabled: boolean;
  endpoint: string;
}

/** Personal access token metadata (web only; the secret is never returned). */
export interface AgentAccessToken {
  id: string;
  name: string;
  tokenPrefix: string;
  /** `sha256:<prefix>` matching audit `actorFingerprint`, for name attribution. */
  fingerprint: string;
  scopes: string[];
  createdAt: string;
  expiresAt: string | null;
  lastUsedAt: string | null;
  revokedAt: string | null;
}

/** Input for creating a personal access token. */
export interface CreateAgentAccessTokenInput {
  name: string;
  expiresAt?: string;
  scopes: string[];
}

/** Created personal access token. `token` is shown exactly once. */
export interface CreatedAgentAccessToken {
  token: string;
  id: string;
  name: string;
  tokenPrefix: string;
  scopes: string[];
  createdAt: string;
  expiresAt: string | null;
}

/** One MCP tool-call audit entry. */
export interface AgentAuditEntry {
  id: string;
  sessionId: string;
  actorKind: string;
  actorFingerprint: string;
  tool: string;
  scopes: string[];
  argsSummary: string | null;
  outcome: string;
  errorMessage: string | null;
  createdAt: string;
}

/** One page of audit entries. */
export interface AgentAuditPage {
  items: AgentAuditEntry[];
  totalCount: number;
  /** Distinct tool names across the whole log (for the Tool filter). */
  availableTools: string[];
}

/** Request to list a page of the agent audit log. All filters are server-side. */
export interface AgentAuditQuery {
  page: number;
  pageSize: number;
  /** Case-insensitive substring search on the tool name. */
  q?: string;
  /** Exact tool names to include. */
  tools?: string[];
  /** Outcomes to include (success | denied | error). */
  outcomes?: string[];
  /** Actor kinds to include (pat | local_token | desktop_bridge). */
  actorKinds?: string[];
}

export interface BackupImportPreview {
  id: string;
  summary: {
    createdAt: string | null;
    appVersion: string | null;
    accountCount: number;
    activityCount: number;
  };
}
