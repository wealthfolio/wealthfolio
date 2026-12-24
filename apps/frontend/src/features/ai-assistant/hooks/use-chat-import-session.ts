import { useTranslation } from "react-i18next";
import { useCallback, useEffect, useMemo, useReducer, useRef } from "react";
import { useQueryClient } from "@tanstack/react-query";

import {
  checkActivitiesImport,
  createAsset,
  importActivities,
  linkAccountTemplate,
  logger,
  parseStatement,
  previewImportAssets,
  saveAccountImportMapping,
} from "@/adapters";
import { omitLocalDraftErrors } from "@/pages/activity/import/utils/draft-validation-messages";
import { draftToActivityImport } from "@/pages/activity/import/utils/draft-utils";
import type {
  ActivityImport,
  ImportAssetPreviewItem,
  ImportMappingData,
  NewAsset,
  ParseConfig,
  ParsedStatement,
  StatementMapping,
} from "@/lib/types";
import type { DraftActivity, DraftActivityStatus } from "@/pages/activity/import/context";
import {
  applyAssetResolution,
  buildImportAssetCandidateFromDraft,
  buildNewAssetFromDraft,
} from "@/pages/activity/import/utils/asset-review-utils";
import {
  reconcileExpenseReversalBoundary,
  validateDraft,
} from "@/pages/activity/import/utils/draft-utils";
import { interpretStatementDrafts } from "@/pages/activity/import/utils/statement-drafts";
import {
  importerFieldMappings,
  templateForImporter,
} from "@/pages/activity/import/utils/statement-importers";
import { ImportType } from "@/lib/types";
import { computeFieldMappings } from "@/pages/activity/import/hooks/use-import-mapping";
import {
  getActivityImportProfileForImportContext,
  getActivityImportProfileForAccountType,
  getActivityImportProfileForResolvedAccountIds,
  isTransactionImportProfile,
  mergeActivityMappingsForImportProfile,
  sanitizeImportMappingForProfile,
  type ActivityImportProfile,
} from "@/pages/activity/import/utils/activity-import-profile";
import { invalidateSpendingCaches } from "@/features/spending/lib/invalidation";
import { QueryKeys } from "@/lib/query-keys";

import type { ImportCsvMappingOutput } from "../types";

// ─────────────────────────────────────────────────────────────────────────────
// Types
// ─────────────────────────────────────────────────────────────────────────────

export type ChatImportFilter = "all" | "valid" | "warning" | "error" | "duplicate" | "skipped";

export interface ChatImportStats {
  total: number;
  valid: number;
  warning: number;
  errors: number;
  duplicates: number;
  skipped: number;
  toImport: number;
}

type ChatImportErrorKey = `ai:importSessionErrors.${
  | "missingCsv"
  | "emptyCsv"
  | "noActivities"
  | "prepareFailed"
  | "revalidateFailed"
  | "nothing"
  | "allInvalid"
  | "importFailed"
  | "reviewAndRetry"}`;

// Only built-in UI errors are translated; adapter diagnostics remain verbatim.
type ChatImportError = string | { key: ChatImportErrorKey };

interface ChatImportState {
  status: "initializing" | "ready" | "submitting" | "submitted" | "error";
  drafts: DraftActivity[];
  assetPreviewItems: ImportAssetPreviewItem[];
  createdAssetIdsByKey: Record<string, string>;
  filter: ChatImportFilter;
  accountId: string;
  accountTypeById: Map<string, string>;
  error: ChatImportError | null;
  importedCount: number;
}

type Action =
  | {
      type: "INIT_OK";
      payload: {
        drafts: DraftActivity[];
        assetPreviewItems: ImportAssetPreviewItem[];
        accountId: string;
        accountTypeById: Map<string, string>;
      };
    }
  | { type: "INIT_ERROR"; payload: ChatImportError }
  | { type: "SET_DRAFTS"; payload: DraftActivity[] }
  | { type: "MERGE_CREATED_ASSET_IDS"; payload: Record<string, string> }
  | {
      type: "BULK_UPDATE";
      payload: { rowIndexes: number[]; updates: Partial<DraftActivity> };
    }
  | { type: "SET_PREVIEW"; payload: ImportAssetPreviewItem[] }
  | { type: "SET_FILTER"; payload: ChatImportFilter }
  | { type: "SET_ACCOUNT"; payload: string }
  | { type: "UPDATE_DRAFT"; payload: { rowIndex: number; updates: Partial<DraftActivity> } }
  | { type: "SUBMITTING" }
  | { type: "SUBMITTED"; payload: number }
  | { type: "ERROR"; payload: ChatImportError };

const INITIAL_STATE: ChatImportState = {
  status: "initializing",
  drafts: [],
  assetPreviewItems: [],
  createdAssetIdsByKey: {},
  filter: "all",
  accountId: "",
  accountTypeById: new Map(),
  error: null,
  importedCount: 0,
};

function reducer(state: ChatImportState, action: Action): ChatImportState {
  switch (action.type) {
    case "INIT_OK":
      return {
        ...state,
        status: "ready",
        drafts: action.payload.drafts,
        assetPreviewItems: action.payload.assetPreviewItems,
        createdAssetIdsByKey: {},
        accountId: action.payload.accountId,
        accountTypeById: action.payload.accountTypeById,
        error: null,
      };
    case "INIT_ERROR":
      return { ...state, status: "error", error: action.payload };
    case "SET_DRAFTS":
      return {
        ...state,
        drafts: action.payload,
        status: state.status === "error" ? "ready" : state.status,
        error: state.status === "error" ? null : state.error,
      };
    case "MERGE_CREATED_ASSET_IDS":
      return {
        ...state,
        createdAssetIdsByKey: {
          ...state.createdAssetIdsByKey,
          ...action.payload,
        },
      };
    case "SET_PREVIEW":
      return { ...state, assetPreviewItems: action.payload };
    case "SET_FILTER":
      return { ...state, filter: action.payload };
    case "SET_ACCOUNT":
      return {
        ...state,
        accountId: action.payload,
        // Propagate the new account AND clear the "Account is required"
        // validation error so the revalidate roundtrip doesn't trail behind
        // the UI. Other errors (symbol/date/amount) are preserved.
        drafts: state.drafts.map((d) => {
          const nextErrors = { ...(d.errors ?? {}) };
          delete nextErrors.accountId;
          return {
            ...d,
            ...reconcileExpenseReversalBoundary(
              d,
              { accountId: action.payload },
              state.accountTypeById,
            ),
            errors: nextErrors,
            localErrorMessages: omitLocalDraftErrors(d.localErrorMessages, ["accountId"]),
          };
        }),
      };
    case "UPDATE_DRAFT": {
      return {
        ...state,
        // Clear any previous confirm error — user is actively editing so
        // the old error is stale. Also reset status to "ready" so the
        // Confirm button re-enables.
        status: state.status === "error" ? "ready" : state.status,
        error: state.status === "error" ? null : state.error,
        drafts: state.drafts.map((d) => {
          if (d.rowIndex !== action.payload.rowIndex) return d;
          const merged = {
            ...d,
            ...reconcileExpenseReversalBoundary(d, action.payload.updates, state.accountTypeById),
            isEdited: true,
          };
          const v = validateDraft(merged, state.accountTypeById);
          return {
            ...merged,
            status: merged.status === "skipped" ? "skipped" : v.status,
            errors: v.errors,
            localErrorMessages: v.localErrorMessages,
            warnings: { ...(merged.warnings ?? {}), ...v.warnings },
          };
        }),
      };
    }
    case "BULK_UPDATE": {
      const indexSet = new Set(action.payload.rowIndexes);
      return {
        ...state,
        status: state.status === "error" ? "ready" : state.status,
        error: state.status === "error" ? null : state.error,
        drafts: state.drafts.map((d) => {
          if (!indexSet.has(d.rowIndex)) return d;
          const merged = {
            ...d,
            ...reconcileExpenseReversalBoundary(d, action.payload.updates, state.accountTypeById),
          };
          if (merged.status === "skipped") return merged;
          const v = validateDraft(merged, state.accountTypeById);
          return {
            ...merged,
            status: v.status,
            errors: v.errors,
            localErrorMessages: v.localErrorMessages,
            warnings: v.warnings,
          };
        }),
      };
    }
    case "SUBMITTING":
      return { ...state, status: "submitting", error: null };
    case "SUBMITTED":
      return { ...state, status: "submitted", importedCount: action.payload };
    case "ERROR":
      return { ...state, status: "error", error: action.payload };
    default:
      return state;
  }
}

// ─────────────────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────────────────

/**
 * Wrap a string of CSV content as a File so it flows through the existing
 * `parseStatement` adapter (which expects a File to cover both tauri + web paths).
 */
/** The parts of a chat import's mapping the statement interpreter reads. */
function statementMapping(
  mapping: ImportMappingData,
  importProfile: ActivityImportProfile,
): StatementMapping {
  return {
    fieldMappings: mapping.fieldMappings,
    activityMappings: mapping.activityMappings,
    symbolMappings: mapping.symbolMappings,
    symbolMappingMeta: mapping.symbolMappingMeta ?? {},
    ignoreAssetFields: isTransactionImportProfile(importProfile),
  };
}

function csvStringAsFile(csvContent: string, name = "import.csv"): File {
  return new File([csvContent], name, { type: "text/csv" });
}

function applyCreatedAssetIdsToDrafts(
  drafts: DraftActivity[],
  createdAssetIdsByKey: Record<string, string>,
): DraftActivity[] {
  if (Object.keys(createdAssetIdsByKey).length === 0) {
    return drafts;
  }

  return drafts.map((draft) => {
    if (draft.assetId) {
      return draft;
    }
    const key = draft.importAssetKey || draft.assetCandidateKey;
    const assetId = key ? createdAssetIdsByKey[key] : undefined;
    if (!assetId) {
      return draft;
    }
    return {
      ...draft,
      assetId,
      importAssetKey: undefined,
    };
  });
}

/**
 * Count how many of the AI's field mappings reference headers that actually
 * exist in the parsed CSV. If the match rate is below 2, the AI's skipTopRows
 * (or similar config) likely shifted the parse window and the field mappings
 * are stale — we should re-run auto-detect against the actual parsed headers.
 */
function countFieldMappingHits(
  fieldMappings: Record<string, unknown>,
  parsedHeaders: string[],
  importProfile: ActivityImportProfile,
): number {
  const headerSet = new Set(parsedHeaders);
  let hits = 0;
  for (const field of importProfile.requiredMappingFields) {
    const value = fieldMappings[field];
    if (!value) continue;
    if (typeof value === "string" && headerSet.has(value)) hits++;
    if (Array.isArray(value) && value.some((v) => headerSet.has(v))) hits++;
  }
  return hits;
}

/**
 * Normalize a ParseConfig coming from the Rust tool (may contain `null` values
 * for optional fields) into the frontend's defaults-filled shape.
 */
function normalizeParseConfig(input: ParseConfig): ParseConfig {
  return {
    hasHeaderRow: input.hasHeaderRow ?? true,
    headerRowIndex: input.headerRowIndex ?? 0,
    delimiter: input.delimiter ?? "auto",
    quoteChar: input.quoteChar ?? '"',
    skipTopRows: input.skipTopRows ?? 0,
    skipBottomRows: input.skipBottomRows ?? 0,
    skipEmptyRows: input.skipEmptyRows ?? true,
    dateFormat: input.dateFormat ?? "auto",
    decimalSeparator: input.decimalSeparator ?? "auto",
    thousandsSeparator: input.thousandsSeparator ?? "auto",
    defaultCurrency: input.defaultCurrency ?? "USD",
  };
}

function resolveAvailableAccountId(
  value: string | null | undefined,
  accounts: ImportCsvMappingOutput["availableAccounts"],
): string | undefined {
  const trimmed = value?.trim();
  if (!trimmed) return undefined;

  return (
    accounts.find((account) => account.id === trimmed)?.id ??
    accounts.find((account) => account.name.toLowerCase() === trimmed.toLowerCase())?.id
  );
}

function normalizeAccountMappings(
  mappings: Record<string, string>,
  accounts: ImportCsvMappingOutput["availableAccounts"],
): Record<string, string> {
  const normalized: Record<string, string> = {};

  for (const account of accounts) {
    normalized[account.id] = account.id;
    normalized[account.name] = account.id;
    normalized[account.name.toLowerCase()] = account.id;
  }

  for (const [rawValue, mappedValue] of Object.entries(mappings)) {
    const key = rawValue.trim();
    if (!key) continue;

    const accountId =
      resolveAvailableAccountId(mappedValue, accounts) ?? resolveAvailableAccountId(key, accounts);
    if (accountId) {
      normalized[key] = accountId;
    }
  }

  return normalized;
}

/**
 * Merge backend check results (errors, warnings, duplicates, enrichment) into
 * the local drafts. Matches the manual wizard's validate flow, minus the
 * dispatch plumbing.
 */
function mergeIssueMaps(
  current: Record<string, string[]>,
  incoming: Record<string, string[]>,
): Record<string, string[]> {
  const merged: Record<string, string[]> = { ...current };
  for (const [key, messages] of Object.entries(incoming)) {
    const existing = merged[key] ?? [];
    const next = [...existing];
    for (const message of messages) {
      if (!next.includes(message)) next.push(message);
    }
    merged[key] = next;
  }
  return merged;
}

function applyBackendValidation(
  drafts: DraftActivity[],
  validated: ActivityImport[],
  accountTypeById: Map<string, string>,
): DraftActivity[] {
  // The first result per line, as `find` would pick, without a scan per draft.
  const validatedByLine = new Map<ActivityImport["lineNumber"], ActivityImport>();
  for (const result of validated) {
    if (!validatedByLine.has(result.lineNumber)) {
      validatedByLine.set(result.lineNumber, result);
    }
  }
  return drafts.map((draft) => {
    const localValidation = validateDraft(draft, accountTypeById);
    const backendResult = validatedByLine.get(draft.rowIndex + 1);
    if (!backendResult) {
      return {
        ...draft,
        errors: localValidation.errors,
        localErrorMessages: localValidation.localErrorMessages,
        warnings: localValidation.warnings,
        duplicateOfId: undefined,
        duplicateOfLineNumber: undefined,
        status: draft.status === "skipped" ? "skipped" : localValidation.status,
      };
    }

    const backendErrors: Record<string, string[]> = {};
    if (backendResult.errors) {
      for (const [key, value] of Object.entries(backendResult.errors)) {
        backendErrors[key] = Array.isArray(value) ? value : [String(value)];
      }
    }
    const backendWarnings: Record<string, string[]> = {};
    if (backendResult.warnings) {
      for (const [key, value] of Object.entries(backendResult.warnings)) {
        backendWarnings[key] = Array.isArray(value) ? value : [String(value)];
      }
    }
    if (!backendResult.isValid && Object.keys(backendErrors).length === 0) {
      backendErrors.general = ["Validation failed"];
    }

    const mergedErrors = mergeIssueMaps(localValidation.errors, backendErrors);
    const mergedWarnings = mergeIssueMaps(localValidation.warnings, backendWarnings);
    const hasErrors = Object.keys(mergedErrors).length > 0;
    const hasWarnings = Object.keys(mergedWarnings).length > 0;

    const newStatus: DraftActivityStatus =
      draft.status === "skipped"
        ? draft.status
        : hasErrors
          ? "error"
          : backendResult.duplicateOfLineNumber !== undefined ||
              backendResult.duplicateOfId !== undefined ||
              backendWarnings._duplicate?.length
            ? "duplicate"
            : hasWarnings
              ? "warning"
              : "valid";

    return {
      ...draft,
      assetId: backendResult.assetId,
      errors: mergedErrors,
      localErrorMessages: localValidation.localErrorMessages,
      warnings: mergedWarnings,
      duplicateOfId: backendResult.duplicateOfId,
      duplicateOfLineNumber: backendResult.duplicateOfLineNumber,
      symbolName: backendResult.symbolName,
      exchangeMic: backendResult.exchangeMic,
      quoteCcy: backendResult.quoteCcy,
      instrumentType: backendResult.instrumentType,
      providerId: backendResult.providerId,
      providerSymbol: backendResult.providerSymbol,
      status: newStatus,
      // Preserve forceImport if the user explicitly set it. Clearing it
      // only when status changes away from "duplicate" would force the
      // user to re-select + force-import after every revalidation cycle.
      forceImport: draft.forceImport ?? false,
    } as DraftActivity;
  });
}

function buildActivitiesToValidate(
  drafts: DraftActivity[],
  defaultCurrency: string,
): ActivityImport[] {
  return drafts
    .filter((d) => d.status !== "skipped" && d.activityType)
    .map(
      (draft) =>
        ({
          accountId: draft.accountId,
          activityType: (draft.activityType || "UNKNOWN") as ActivityImport["activityType"],
          date: draft.activityDate || "",
          symbol: draft.symbol || "",
          assetId: draft.assetId,
          exchangeMic: draft.exchangeMic,
          quoteCcy: draft.quoteCcy,
          instrumentType: draft.instrumentType,
          quoteMode: draft.quoteMode as ActivityImport["quoteMode"],
          providerId: draft.providerId,
          providerSymbol: draft.providerSymbol,
          isin: draft.isin,
          quantity: draft.quantity,
          unitPrice: draft.unitPrice,
          amount: draft.amount,
          currency: draft.currency || defaultCurrency,
          fee: draft.fee,
          isDraft: true,
          isValid:
            draft.status === "valid" ||
            draft.status === "warning" ||
            (draft.status === "duplicate" && !!draft.forceImport),
          lineNumber: draft.rowIndex + 1,
          comment: draft.comment,
          description: draft.description,
          payee: draft.payee,
          fxRate: draft.fxRate,
          subtype: draft.subtype,
          forceImport: draft.forceImport ?? false,
          sourceRecordId: draft.sourceRecordId,
        }) satisfies Partial<ActivityImport>,
    ) as ActivityImport[];
}

/**
 * Rows sent to the check and the import, as the import wizard sends them:
 * duplicates too. A stored activity matches at most one incoming row, the
 * first in file order, so leaving out the row that matched it would let a
 * later row take that match and be skipped.
 */
function isDraftInImportBatch(draft: DraftActivity): boolean {
  return isImportableDraft(draft) || draft.status === "duplicate";
}

function computeStats(drafts: DraftActivity[]): ChatImportStats {
  const stats: ChatImportStats = {
    total: drafts.length,
    valid: 0,
    warning: 0,
    errors: 0,
    duplicates: 0,
    skipped: 0,
    toImport: 0,
  };
  for (const d of drafts) {
    switch (d.status) {
      case "valid":
        stats.valid++;
        stats.toImport++;
        break;
      case "warning":
        stats.warning++;
        stats.toImport++;
        break;
      case "duplicate":
        stats.duplicates++;
        if (d.forceImport) stats.toImport++;
        break;
      case "error":
        stats.errors++;
        break;
      case "skipped":
        stats.skipped++;
        break;
    }
  }
  return stats;
}

function isImportableDraft(draft: DraftActivity): boolean {
  return (
    draft.status === "valid" ||
    draft.status === "warning" ||
    (draft.status === "duplicate" && !!draft.forceImport)
  );
}

function filterDrafts(drafts: DraftActivity[], filter: ChatImportFilter): DraftActivity[] {
  if (filter === "all") return drafts;
  return drafts.filter((d) => {
    if (filter === "valid") return d.status === "valid";
    if (filter === "warning") return d.status === "warning";
    if (filter === "error") return d.status === "error";
    if (filter === "duplicate") return d.status === "duplicate";
    if (filter === "skipped") return d.status === "skipped";
    return true;
  });
}

// ─────────────────────────────────────────────────────────────────────────────
// Hook
// ─────────────────────────────────────────────────────────────────────────────

interface UseChatImportSessionOptions {
  mapping: ImportCsvMappingOutput | null;
  /** Records the import in the chat's tool result; see `useToolResultMark`. */
  markToolResult?: (resultPatch: Record<string, unknown>) => Promise<boolean>;
  /** Flag from the persisted tool result — skips initialization if already submitted. */
  submittedFromResult?: boolean;
  submittedCountFromResult?: number;
}

export interface UseChatImportSessionResult {
  status: ChatImportState["status"];
  error: string | null;
  drafts: DraftActivity[];
  filteredDrafts: DraftActivity[];
  stats: ChatImportStats;
  filter: ChatImportFilter;
  setFilter: (filter: ChatImportFilter) => void;
  accountId: string;
  setAccountId: (accountId: string) => void;
  assetPreviewItems: ImportAssetPreviewItem[];
  importProfile: ActivityImportProfile;
  submitted: boolean;
  importedCount: number;
  canConfirm: boolean;
  isSubmitting: boolean;
  editDraft: (rowIndex: number, updates: Partial<DraftActivity>) => void;
  skipRow: (rowIndex: number) => void;
  forceImport: (rowIndex: number) => void;
  bulkSkip: (rowIndexes: number[]) => void;
  bulkUnskip: (rowIndexes: number[]) => void;
  bulkForceImport: (rowIndexes: number[]) => void;
  bulkSetAccount: (rowIndexes: number[], accountId: string) => void;
  applyAssetResolution: (key: string, draft: NewAsset, options: { assetId?: string }) => void;
  revalidate: () => Promise<void>;
  confirm: () => Promise<void>;
}

export function useChatImportSession({
  mapping,
  markToolResult,
  submittedFromResult,
  submittedCountFromResult,
}: UseChatImportSessionOptions): UseChatImportSessionResult {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const [state, dispatch] = useReducer(reducer, INITIAL_STATE);

  const mappingRef = useRef(mapping);
  mappingRef.current = mapping;
  const effectiveMappingRef = useRef<ImportMappingData | null>(null);
  // The profile the current drafts were read with. The rows' accounts can
  // suggest another one, as when some rows still need an account.
  const readProfileRef = useRef<ActivityImportProfile | null>(null);

  // On mount (once per mapping), bootstrap drafts + preview items.
  const initializedRef = useRef(false);
  useEffect(() => {
    if (initializedRef.current) return;
    if (!mapping) return;

    // If the tool result already says submitted, short-circuit.
    if (submittedFromResult) {
      initializedRef.current = true;
      dispatch({ type: "SUBMITTED", payload: submittedCountFromResult ?? 0 });
      return;
    }

    initializedRef.current = true;
    let cancelled = false;

    (async () => {
      try {
        if (!mapping.csvContent) {
          dispatch({
            type: "INIT_ERROR",
            payload: { key: "ai:importSessionErrors.missingCsv" },
          });
          return;
        }

        const applied = mapping.appliedMapping;
        const accountTypeById = new Map(
          mapping.availableAccounts.map((account) => [account.id, account.accountType ?? ""]),
        );
        const accountMappings = normalizeAccountMappings(
          applied.accountMappings ?? {},
          mapping.availableAccounts,
        );
        const validAccountIds = new Set(mapping.availableAccounts.map((account) => account.id));

        // Prefer AI's inferred account → saved mapping's account → single
        // available account, but only when the ID/name exists in this app
        // session. Stale account IDs from older demo DBs must not validate.
        const inferredAccountId =
          resolveAvailableAccountId(mapping.accountId, mapping.availableAccounts) ??
          resolveAvailableAccountId(applied.accountId, mapping.availableAccounts) ??
          "";
        const accountId =
          inferredAccountId ||
          (mapping.availableAccounts.length === 1 ? mapping.availableAccounts[0].id : "");

        // The tool already moved skipTopRows to the row holding the mapped headers.
        const parseConfig = normalizeParseConfig(mapping.parseConfig);
        const csvFile = csvStringAsFile(mapping.csvContent);
        const parsed: ParsedStatement = await parseStatement(csvFile, parseConfig);
        if (cancelled) return;

        const aiFieldMappings = (applied.fieldMappings ?? {}) as Record<string, unknown>;
        const importProfile = getActivityImportProfileForImportContext({
          defaultAccountId: accountId,
          accounts: mapping.availableAccounts,
          headers: parsed.headers,
          parsedRows: parsed.rows,
          fieldMappings: aiFieldMappings as Record<string, string | string[]>,
          accountMappings,
        });
        const hits = countFieldMappingHits(aiFieldMappings, parsed.headers, importProfile);

        // A built-in importer reads every column; only its account and type
        // columns are kept, for review.
        const effectiveFieldMappings: Record<string, string | string[]> = mapping.importer
          ? importerFieldMappings(mapping.importer)
          : hits >= 2
            ? computeFieldMappings(
                parsed.headers,
                aiFieldMappings as Record<string, string | string[]>,
                importProfile,
              )
            : computeFieldMappings(parsed.headers, undefined, importProfile);
        const effectiveParseConfig = {
          ...parseConfig,
          dateFormat: parsed.detectedConfig.dateFormat ?? parseConfig.dateFormat ?? "auto",
          decimalSeparator:
            parsed.detectedConfig.decimalSeparator ?? parseConfig.decimalSeparator ?? "auto",
          thousandsSeparator:
            parsed.detectedConfig.thousandsSeparator ?? parseConfig.thousandsSeparator ?? "auto",
          defaultCurrency:
            parsed.detectedConfig.defaultCurrency ?? parseConfig.defaultCurrency ?? "USD",
        };
        const effectiveMapping = sanitizeImportMappingForProfile(
          {
            ...applied,
            fieldMappings: effectiveFieldMappings,
            activityMappings: mergeActivityMappingsForImportProfile(
              applied.activityMappings ?? {},
              importProfile,
            ),
            symbolMappings: applied.symbolMappings ?? {},
            accountMappings,
            symbolMappingMeta: applied.symbolMappingMeta ?? {},
            parseConfig: effectiveParseConfig,
          },
          importProfile,
        );
        effectiveMappingRef.current = effectiveMapping;

        const drafts = await interpretStatementDrafts(
          csvFile,
          effectiveParseConfig,
          statementMapping(effectiveMapping, importProfile),
          {
            parsedRows: parsed.rows,
            headers: parsed.headers,
            fieldMappings: effectiveMapping.fieldMappings,
            accountMappings: effectiveMapping.accountMappings ?? {},
            defaultCurrency: effectiveParseConfig.defaultCurrency,
            defaultAccountId: accountId,
            validAccountIds,
            accountTypeById,
            leaveUnmatchedAccounts: true,
          },
          mapping.importer,
        );
        if (cancelled) return;

        if (drafts.length === 0) {
          dispatch({
            type: "INIT_ERROR",
            payload:
              parsed.rows.length === 0
                ? { key: "ai:importSessionErrors.emptyCsv" }
                : { key: "ai:importSessionErrors.noActivities" },
          });
          return;
        }

        // Only run backend validation + asset preview on rows with an account.
        // The user can pick one from the dropdown, which triggers revalidation
        // with that account ID, or in the row.
        const draftsWithAccount = drafts.filter((draft) => !!draft.accountId);
        const hasAccounts = drafts.every(
          (draft) => draft.status === "skipped" || !!draft.accountId,
        );
        const activitiesToValidate = buildActivitiesToValidate(
          draftsWithAccount,
          parseConfig.defaultCurrency ?? "USD",
        );
        const candidates = importProfile.assetResolutionEnabled
          ? draftsWithAccount
              .map(buildImportAssetCandidateFromDraft)
              .filter((c): c is NonNullable<typeof c> => c !== null)
              .filter((c, i, arr) => arr.findIndex((x) => x.key === c.key) === i)
          : [];

        // Backend validation + asset preview are best-effort. If they fail,
        // proceed with local-only validation. The user can still review,
        // edit, and import.
        let validated: ActivityImport[] = [];
        let preview: ImportAssetPreviewItem[] = [];
        try {
          [validated, preview] = await Promise.all([
            activitiesToValidate.length > 0
              ? checkActivitiesImport({ activities: activitiesToValidate })
              : Promise.resolve([] as ActivityImport[]),
            candidates.length > 0
              ? previewImportAssets({ candidates })
              : Promise.resolve([] as ImportAssetPreviewItem[]),
          ]);
        } catch (err) {
          logger.warn(
            "[ChatImport] Backend validation failed (proceeding with local validation):",
            err instanceof Error ? err.message : String(err),
          );
        }
        if (cancelled) return;

        let nextDrafts = drafts;
        if (validated.length > 0) {
          nextDrafts = applyBackendValidation(nextDrafts, validated, accountTypeById);
        }
        for (const item of preview) {
          if (!item.draft) continue;
          if (item.status === "EXISTING_ASSET") {
            nextDrafts = applyAssetResolution(nextDrafts, item.key, item.draft, {
              assetId: item.assetId,
            });
          } else if (item.status === "AUTO_RESOLVED_NEW_ASSET") {
            nextDrafts = applyAssetResolution(nextDrafts, item.key, item.draft, {
              importAssetKey: item.key,
            });
          }
        }

        readProfileRef.current = importProfile;
        dispatch({
          type: "INIT_OK",
          payload: {
            drafts: nextDrafts,
            assetPreviewItems: preview,
            // Not shown as chosen for the whole file while a row lacks one, so
            // picking it in the dropdown applies it.
            accountId: hasAccounts ? accountId : "",
            accountTypeById,
          },
        });
      } catch (err) {
        if (cancelled) return;
        const message: ChatImportError =
          err instanceof Error
            ? err.message
            : typeof err === "string"
              ? err
              : { key: "ai:importSessionErrors.prepareFailed" };
        logger.error(
          "[ChatImport] Init failed:",
          typeof message === "string" ? message : message.key,
        );
        dispatch({ type: "INIT_ERROR", payload: message });
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [mapping, submittedFromResult, submittedCountFromResult]);

  const revalidate = useCallback(async () => {
    const current = mappingRef.current;
    if (!current) return;
    try {
      const defaultCurrency = current.parseConfig.defaultCurrency ?? "USD";
      const activitiesToValidate = buildActivitiesToValidate(state.drafts, defaultCurrency);
      if (activitiesToValidate.length === 0) return;
      const validated = await checkActivitiesImport({ activities: activitiesToValidate });
      const merged = applyBackendValidation(state.drafts, validated, state.accountTypeById);
      dispatch({ type: "SET_DRAFTS", payload: merged });
    } catch (err) {
      dispatch({
        type: "ERROR",
        payload:
          err instanceof Error ? err.message : { key: "ai:importSessionErrors.revalidateFailed" },
      });
    }
  }, [state.accountTypeById, state.drafts]);

  const editDraft = useCallback((rowIndex: number, updates: Partial<DraftActivity>) => {
    dispatch({ type: "UPDATE_DRAFT", payload: { rowIndex, updates } });
  }, []);

  const skipRow = useCallback((rowIndex: number) => {
    dispatch({
      type: "UPDATE_DRAFT",
      payload: { rowIndex, updates: { status: "skipped", skipReason: "Manual" } },
    });
  }, []);

  const forceImport = useCallback((rowIndex: number) => {
    dispatch({
      type: "UPDATE_DRAFT",
      payload: { rowIndex, updates: { forceImport: true } },
    });
  }, []);

  const bulkSkip = useCallback((rowIndexes: number[]) => {
    dispatch({
      type: "BULK_UPDATE",
      payload: { rowIndexes, updates: { status: "skipped" as const, skipReason: "Manual" } },
    });
  }, []);

  const bulkUnskip = useCallback((rowIndexes: number[]) => {
    dispatch({
      type: "BULK_UPDATE",
      payload: { rowIndexes, updates: { status: "valid" as const, skipReason: undefined } },
    });
  }, []);

  const bulkForceImport = useCallback((rowIndexes: number[]) => {
    dispatch({
      type: "BULK_UPDATE",
      payload: { rowIndexes, updates: { forceImport: true } },
    });
  }, []);

  const bulkSetAccount = useCallback((rowIndexes: number[], accountId: string) => {
    dispatch({ type: "BULK_UPDATE", payload: { rowIndexes, updates: { accountId } } });
  }, []);

  const draftsRef = useRef(state.drafts);
  draftsRef.current = state.drafts;

  const applyAssetResolutionCb = useCallback(
    (key: string, assetDraft: NewAsset, options: { assetId?: string }) => {
      const next = applyAssetResolution(draftsRef.current, key, assetDraft, {
        assetId: options.assetId,
        importAssetKey: options.assetId ? undefined : key,
      });
      dispatch({ type: "SET_DRAFTS", payload: next });
    },
    [],
  );

  // Track the draftRevision at the time we kicked off each background
  // revalidate so late responses can't overwrite fresher state.
  const revalidateRunRef = useRef(0);

  const importProfile = useMemo(() => {
    const current = mappingRef.current;
    return getActivityImportProfileForResolvedAccountIds(
      current?.availableAccounts ?? [],
      state.accountId
        ? [state.accountId]
        : state.drafts.map((draft) => draft.accountId).filter(Boolean),
    );
  }, [state.accountId, state.drafts]);

  const setAccountId = useCallback(
    (accountId: string) => {
      dispatch({ type: "SET_ACCOUNT", payload: accountId });

      // After the account changes, re-ask the backend to validate — the
      // rows had "Account is required" errors at init, and the backend
      // may also enrich symbols / flag duplicates differently under the
      // new account.
      const current = mappingRef.current;
      if (!current || !accountId) return;

      const run = ++revalidateRunRef.current;
      (async () => {
        try {
          const nextProfile = getActivityImportProfileForAccountType(
            state.accountTypeById.get(accountId),
          );
          const defaultCurrency = current.parseConfig.defaultCurrency ?? "USD";
          let nextDrafts: DraftActivity[];
          let shouldClearPreview = false;

          const readsFileAgain = nextProfile !== readProfileRef.current && !!current.csvContent;
          if (readsFileAgain) {
            const applied = current.appliedMapping;
            const sourceMapping = effectiveMappingRef.current ?? applied;
            const parseConfig = normalizeParseConfig(
              sourceMapping.parseConfig ?? current.parseConfig,
            );
            const csvFile = csvStringAsFile(current.csvContent);
            const parsed = await parseStatement(csvFile, parseConfig);
            const accountMappings = normalizeAccountMappings(
              sourceMapping.accountMappings ?? {},
              current.availableAccounts,
            );
            const fieldMappings = current.importer
              ? importerFieldMappings(current.importer)
              : computeFieldMappings(
                  parsed.headers,
                  sourceMapping.fieldMappings as Record<string, string | string[]>,
                  nextProfile,
                );
            const effectiveParseConfig = {
              ...parseConfig,
              dateFormat: parsed.detectedConfig.dateFormat ?? parseConfig.dateFormat ?? "auto",
              decimalSeparator:
                parsed.detectedConfig.decimalSeparator ?? parseConfig.decimalSeparator ?? "auto",
              thousandsSeparator:
                parsed.detectedConfig.thousandsSeparator ??
                parseConfig.thousandsSeparator ??
                "auto",
              defaultCurrency:
                parsed.detectedConfig.defaultCurrency ?? parseConfig.defaultCurrency ?? "USD",
            };
            const effectiveMapping = sanitizeImportMappingForProfile(
              {
                ...sourceMapping,
                fieldMappings,
                activityMappings: mergeActivityMappingsForImportProfile(
                  sourceMapping.activityMappings ?? {},
                  nextProfile,
                ),
                symbolMappings: sourceMapping.symbolMappings ?? {},
                accountMappings,
                symbolMappingMeta: sourceMapping.symbolMappingMeta ?? {},
                parseConfig: effectiveParseConfig,
              },
              nextProfile,
            );
            effectiveMappingRef.current = effectiveMapping;

            nextDrafts = await interpretStatementDrafts(
              csvFile,
              effectiveParseConfig,
              statementMapping(effectiveMapping, nextProfile),
              {
                parsedRows: parsed.rows,
                headers: parsed.headers,
                fieldMappings: effectiveMapping.fieldMappings,
                // Picked for the whole file, whatever accounts it names.
                accountMappings: {},
                defaultCurrency: effectiveParseConfig.defaultCurrency,
                defaultAccountId: accountId,
                validAccountIds: new Set(),
                accountTypeById: state.accountTypeById,
              },
              current.importer,
            );
            if (!nextProfile.assetResolutionEnabled) {
              shouldClearPreview = true;
            }
          } else {
            nextDrafts = state.drafts.map((d) => {
              const nextErrors = { ...(d.errors ?? {}) };
              delete nextErrors.accountId;
              return {
                ...d,
                ...reconcileExpenseReversalBoundary(d, { accountId }, state.accountTypeById),
                errors: nextErrors,
                localErrorMessages: omitLocalDraftErrors(d.localErrorMessages, ["accountId"]),
              };
            });
          }

          const activitiesToValidate = buildActivitiesToValidate(nextDrafts, defaultCurrency);
          if (activitiesToValidate.length === 0) return;
          const validated = await checkActivitiesImport({ activities: activitiesToValidate });
          if (run !== revalidateRunRef.current) return;
          const merged = applyBackendValidation(nextDrafts, validated, state.accountTypeById);
          if (readsFileAgain) readProfileRef.current = nextProfile;
          if (shouldClearPreview) {
            dispatch({ type: "SET_PREVIEW", payload: [] });
          }
          dispatch({ type: "SET_DRAFTS", payload: merged });
        } catch (err) {
          if (run !== revalidateRunRef.current) return;
          dispatch({
            type: "ERROR",
            payload:
              err instanceof Error
                ? err.message
                : { key: "ai:importSessionErrors.revalidateFailed" },
          });
        }
      })();
    },
    [state.accountTypeById, state.drafts],
  );

  const setFilter = useCallback((filter: ChatImportFilter) => {
    dispatch({ type: "SET_FILTER", payload: filter });
  }, []);

  const confirm = useCallback(async () => {
    const current = mappingRef.current;
    if (!current) return;

    dispatch({ type: "SUBMITTING" });
    const newlyCreatedAssetIdsByKey: Record<string, string> = {};

    try {
      // Step 1: re-run backend validation on importable drafts so we catch
      // any issues the local-only validateDraft missed (quoteCcy, asset
      // resolution, duplicates, etc.).
      if (!state.drafts.some(isImportableDraft)) {
        dispatch({ type: "ERROR", payload: { key: "ai:importSessionErrors.nothing" } });
        return;
      }

      const defaultCurrency = current.parseConfig.defaultCurrency ?? "USD";
      const toValidate = buildActivitiesToValidate(
        state.drafts.filter(isDraftInImportBatch),
        defaultCurrency,
      );
      const validated = await checkActivitiesImport({ activities: toValidate });

      // Merge backend results back so the grid reflects the latest state.
      const mergedDrafts = applyBackendValidation(state.drafts, validated, state.accountTypeById);
      dispatch({ type: "SET_DRAFTS", payload: mergedDrafts });

      // Step 2: filter again after backend validation — only import rows the
      // backend also considers valid.
      const confirmedDrafts = mergedDrafts.filter(isDraftInImportBatch);
      if (!confirmedDrafts.some(isImportableDraft)) {
        dispatch({
          type: "ERROR",
          payload: { key: "ai:importSessionErrors.allInvalid" },
        });
        return;
      }

      // Step 3: create pending assets, then import the validated activities.
      const createdAssetIdsByKey = { ...state.createdAssetIdsByKey };
      const pendingAssets = new Map<string, NewAsset>();

      for (const item of state.assetPreviewItems) {
        if (item.status !== "AUTO_RESOLVED_NEW_ASSET" || !item.draft) {
          continue;
        }
        if (!createdAssetIdsByKey[item.key]) {
          pendingAssets.set(item.key, item.draft);
        }
      }

      for (const draft of confirmedDrafts) {
        if (draft.assetId || !isImportableDraft(draft)) {
          continue;
        }
        const key = draft.importAssetKey || draft.assetCandidateKey;
        if (!key || createdAssetIdsByKey[key] || pendingAssets.has(key)) {
          continue;
        }
        const assetDraft = buildNewAssetFromDraft(draft);
        if (assetDraft) {
          pendingAssets.set(key, assetDraft);
        }
      }

      for (const [key, assetDraft] of pendingAssets.entries()) {
        const created = await createAsset(assetDraft);
        createdAssetIdsByKey[key] = created.id;
        newlyCreatedAssetIdsByKey[key] = created.id;
      }

      if (Object.keys(newlyCreatedAssetIdsByKey).length > 0) {
        dispatch({ type: "MERGE_CREATED_ASSET_IDS", payload: newlyCreatedAssetIdsByKey });
      }

      const draftsWithCreatedAssets = applyCreatedAssetIdsToDrafts(
        mergedDrafts,
        createdAssetIdsByKey,
      );
      if (draftsWithCreatedAssets !== mergedDrafts) {
        dispatch({ type: "SET_DRAFTS", payload: draftsWithCreatedAssets });
      }

      const confirmedDraftsWithAssets = applyCreatedAssetIdsToDrafts(
        confirmedDrafts,
        createdAssetIdsByKey,
      );
      const activitiesToImport = confirmedDraftsWithAssets.map(draftToActivityImport);
      const result = await importActivities({ activities: activitiesToImport });
      const importedCount = result.summary?.imported ?? 0;

      // If the backend reports failure, stay on the grid with errors.
      if (!result.summary?.success || importedCount === 0) {
        // Merge any per-row errors from the import result back into drafts.
        if (result.activities?.length) {
          const postImportDrafts = applyBackendValidation(
            draftsWithCreatedAssets,
            result.activities,
            state.accountTypeById,
          );
          dispatch({ type: "SET_DRAFTS", payload: postImportDrafts });
        }
        dispatch({
          type: "ERROR",
          payload: result.summary?.errorMessage ?? { key: "ai:importSessionErrors.reviewAndRetry" },
        });
        return;
      }

      await Promise.all([
        queryClient.invalidateQueries({ queryKey: [QueryKeys.ACTIVITY_DATA] }),
        queryClient.invalidateQueries({ queryKey: [QueryKeys.ACTIVITIES] }),
        queryClient.invalidateQueries({ queryKey: [QueryKeys.IMPORT_RUNS] }),
      ]);
      invalidateSpendingCaches(queryClient);

      // Step 4: success path — save template + persist tool result.
      // A file a built-in importer read links the account to the importer's
      // template, as picking it in the import wizard does; no mapping is saved.
      const importerTemplateId = current.importer && templateForImporter(current.importer);
      if (state.accountId && importerTemplateId) {
        try {
          await linkAccountTemplate(state.accountId, importerTemplateId, ImportType.ACTIVITY);
        } catch (err) {
          logger.error("Failed to link the importer's template:", err);
        }
      } else if (state.accountId) {
        try {
          const accountName =
            current.availableAccounts.find((a) => a.id === state.accountId)?.name ?? "";
          const sourceMapping = effectiveMappingRef.current ?? current.appliedMapping;
          const accountMappingsToSave = current.appliedMapping.accountMappings ?? {};
          const mappingToSave: ImportMappingData = sanitizeImportMappingForProfile(
            {
              ...sourceMapping,
              activityMappings: mergeActivityMappingsForImportProfile(
                sourceMapping.activityMappings ?? {},
                importProfile,
              ),
              symbolMappings: sourceMapping.symbolMappings ?? {},
              accountMappings: accountMappingsToSave,
              symbolMappingMeta: sourceMapping.symbolMappingMeta ?? {},
            },
            importProfile,
          );
          await saveAccountImportMapping({
            ...mappingToSave,
            accountId: state.accountId,
            name: sourceMapping.name || `AI Import — ${accountName}`.trim(),
          });
        } catch (err) {
          logger.error("Failed to save import template:", err);
        }
      }

      await markToolResult?.({
        submitted: true,
        importedCount,
        importRunId: result.importRunId,
        submittedAt: new Date().toISOString(),
      });

      dispatch({ type: "SUBMITTED", payload: importedCount });
    } catch (err) {
      if (Object.keys(newlyCreatedAssetIdsByKey).length > 0) {
        dispatch({ type: "MERGE_CREATED_ASSET_IDS", payload: newlyCreatedAssetIdsByKey });
      }
      dispatch({
        type: "ERROR",
        payload:
          err instanceof Error ? err.message : { key: "ai:importSessionErrors.importFailed" },
      });
    }
  }, [
    state.drafts,
    state.accountId,
    state.assetPreviewItems,
    state.createdAssetIdsByKey,
    state.accountTypeById,
    importProfile,
    markToolResult,
    queryClient,
  ]);

  const stats = useMemo(() => computeStats(state.drafts), [state.drafts]);
  const filteredDrafts = useMemo(
    () => filterDrafts(state.drafts, state.filter),
    [state.drafts, state.filter],
  );
  const importableDrafts = useMemo(() => state.drafts.filter(isImportableDraft), [state.drafts]);
  const canConfirm =
    state.status === "ready" &&
    importableDrafts.length > 0 &&
    importableDrafts.every((draft) => Boolean(draft.accountId?.trim()));
  const isSubmitting = state.status === "submitting";
  const submitted = state.status === "submitted";

  return {
    status: state.status,
    error:
      state.error === null || typeof state.error === "string" ? state.error : t(state.error.key),
    drafts: state.drafts,
    filteredDrafts,
    stats,
    filter: state.filter,
    setFilter,
    accountId: state.accountId,
    setAccountId,
    assetPreviewItems: state.assetPreviewItems,
    importProfile,
    submitted,
    importedCount: state.importedCount,
    canConfirm,
    isSubmitting,
    editDraft,
    skipRow,
    forceImport,
    bulkSkip,
    bulkUnskip,
    bulkForceImport,
    bulkSetAccount,
    applyAssetResolution: applyAssetResolutionCb,
    revalidate,
    confirm,
  };
}
