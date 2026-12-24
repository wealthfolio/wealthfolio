import { useTranslation } from "react-i18next";
import { useCallback, useEffect, useMemo, useReducer, useRef } from "react";
import { useQueryClient } from "@tanstack/react-query";

import {
  checkActivitiesImport,
  createAsset,
  getAccounts,
  importActivities,
  linkAccountTemplate,
  logger,
  parseStatement,
  previewImportAssets,
  saveAccountImportMapping,
} from "@/adapters";
import { draftToActivityImport } from "@/pages/activity/import/utils/draft-utils";
import type {
  Account,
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
  DEFAULT_ACTIVITY_IMPORT_PROFILE,
  getActivityImportProfileForResolvedAccountIds,
  isTransactionImportProfile,
  mergeActivityMappingsForImportProfile,
  sanitizeImportMappingForProfile,
  type ActivityImportProfile,
} from "@/pages/activity/import/utils/activity-import-profile";
import { invalidateSpendingCaches } from "@/features/spending/lib/invalidation";
import { ImportFormat } from "@/lib/constants";
import { QueryKeys } from "@/lib/query-keys";

import {
  accountsChosen,
  chosenAccountIds,
  DONT_IMPORT,
  matchFileAccounts,
  readFileAccounts,
  type AccountChoices,
  type FileAccount,
} from "../lib/file-accounts";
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
  /** "accounts" asks where the file's accounts go; the file is read after it. */
  status: "initializing" | "accounts" | "ready" | "submitting" | "submitted" | "error";
  drafts: DraftActivity[];
  assetPreviewItems: ImportAssetPreviewItem[];
  createdAssetIdsByKey: Record<string, string>;
  filter: ChatImportFilter;
  fileAccounts: FileAccount[];
  accountChoices: AccountChoices;
  accountTypeById: Map<string, string>;
  /** How the drafts were read, from the types of the chosen accounts. */
  importProfile: ActivityImportProfile;
  error: ChatImportError | null;
  importedCount: number;
}

type Action =
  | {
      type: "FILE_OPENED";
      payload: {
        fileAccounts: FileAccount[];
        accountChoices: AccountChoices;
        accountTypeById: Map<string, string>;
      };
    }
  | { type: "CHOOSE_ACCOUNTS" }
  | { type: "KEEP_ACCOUNTS" }
  | { type: "READING"; payload: AccountChoices }
  | {
      type: "INIT_OK";
      payload: {
        drafts: DraftActivity[];
        assetPreviewItems: ImportAssetPreviewItem[];
        importProfile: ActivityImportProfile;
      };
    }
  | { type: "INIT_ERROR"; payload: ChatImportError }
  | { type: "SET_DRAFTS"; payload: DraftActivity[] }
  | { type: "MERGE_CREATED_ASSET_IDS"; payload: Record<string, string> }
  | {
      type: "BULK_UPDATE";
      payload: { rowIndexes: number[]; updates: Partial<DraftActivity> };
    }
  | { type: "SET_FILTER"; payload: ChatImportFilter }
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
  fileAccounts: [],
  accountChoices: {},
  accountTypeById: new Map(),
  importProfile: DEFAULT_ACTIVITY_IMPORT_PROFILE,
  error: null,
  importedCount: 0,
};

function reducer(state: ChatImportState, action: Action): ChatImportState {
  switch (action.type) {
    case "FILE_OPENED":
      return { ...state, ...action.payload };
    case "CHOOSE_ACCOUNTS":
      return { ...state, status: "accounts", error: null };
    case "KEEP_ACCOUNTS":
      return { ...state, status: "ready" };
    case "READING":
      return { ...state, status: "initializing", accountChoices: action.payload, drafts: [] };
    case "INIT_OK":
      return {
        ...state,
        status: "ready",
        drafts: action.payload.drafts,
        assetPreviewItems: action.payload.assetPreviewItems,
        createdAssetIdsByKey: {},
        importProfile: action.payload.importProfile,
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
    case "SET_FILTER":
      return { ...state, filter: action.payload };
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

/** The opened file, kept to read it again when its accounts change. */
interface ImportFile {
  csvFile: File;
  parsed: ParsedStatement;
  parseConfig: ParseConfig;
  accountColumn: string | string[] | undefined;
  accounts: Account[];
}

function accountTypes(accounts: readonly Account[]): Map<string, string> {
  return new Map(accounts.map((account) => [account.id, account.accountType ?? ""]));
}

function initError(err: unknown): ChatImportError {
  const error: ChatImportError =
    err instanceof Error
      ? err.message
      : typeof err === "string"
        ? err
        : { key: "ai:importSessionErrors.prepareFailed" };
  logger.error("[ChatImport] Init failed:", typeof error === "string" ? error : error.key);
  return error;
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
 * The columns the file is read with. A built-in importer reads every column;
 * only its account and type columns are kept, for review.
 */
function fileFieldMappings(
  mapping: ImportCsvMappingOutput,
  parsed: ParsedStatement,
  importProfile: ActivityImportProfile,
): Record<string, string | string[]> {
  if (mapping.importer) return importerFieldMappings(mapping.importer);
  const fromTool = (mapping.appliedMapping.fieldMappings ?? {}) as Record<
    string,
    string | string[]
  >;
  const hits = countFieldMappingHits(fromTool, parsed.headers, importProfile);
  const columns = computeFieldMappings(
    parsed.headers,
    hits >= 2 ? fromTool : undefined,
    importProfile,
  );
  // Kept whatever the hits: without it, rows of several accounts look like one's.
  const account = fromTool[ImportFormat.ACCOUNT];
  return [account].flat().some((header) => header && parsed.headers.includes(header))
    ? { ...columns, [ImportFormat.ACCOUNT]: account }
    : columns;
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
  fileAccounts: FileAccount[];
  accountChoices: AccountChoices;
  /** Reads the file for these accounts, dropping any edits to its rows. */
  chooseAccounts: (choices: AccountChoices) => void;
  /** Goes back to choosing accounts; `keepAccounts` returns to the same rows. */
  changeAccounts: () => void;
  keepAccounts: () => void;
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

  const fileRef = useRef<ImportFile | null>(null);

  // Reads the opened file for the accounts its rows go to, then checks it.
  // Runs again, from the tool's mapping, whenever those accounts change.
  const readFile = useCallback(async (choices: AccountChoices) => {
    const current = mappingRef.current;
    const file = fileRef.current;
    if (!current || !file) return;

    dispatch({ type: "READING", payload: choices });
    try {
      const { csvFile, parsed, accountColumn, accounts } = file;
      const applied = current.appliedMapping;
      const accountIds = chosenAccountIds(choices);
      const importProfile = getActivityImportProfileForResolvedAccountIds(accounts, accountIds);
      const accountTypeById = accountTypes(accounts);
      const parseConfig = {
        ...file.parseConfig,
        dateFormat: parsed.detectedConfig.dateFormat ?? file.parseConfig.dateFormat ?? "auto",
        decimalSeparator:
          parsed.detectedConfig.decimalSeparator ?? file.parseConfig.decimalSeparator ?? "auto",
        thousandsSeparator:
          parsed.detectedConfig.thousandsSeparator ?? file.parseConfig.thousandsSeparator ?? "auto",
        defaultCurrency:
          parsed.detectedConfig.defaultCurrency ?? file.parseConfig.defaultCurrency ?? "USD",
      };
      const { [ImportFormat.ACCOUNT]: _account, ...fieldMappings } = fileFieldMappings(
        current,
        parsed,
        importProfile,
      );
      const effectiveMapping = sanitizeImportMappingForProfile(
        {
          ...applied,
          // The column the accounts were chosen from.
          fieldMappings: accountColumn
            ? { ...fieldMappings, [ImportFormat.ACCOUNT]: accountColumn }
            : fieldMappings,
          activityMappings: mergeActivityMappingsForImportProfile(
            applied.activityMappings ?? {},
            importProfile,
          ),
          symbolMappings: applied.symbolMappings ?? {},
          symbolMappingMeta: applied.symbolMappingMeta ?? {},
          accountMappings: {
            ...applied.accountMappings,
            ...Object.fromEntries(
              Object.entries(choices).filter(
                ([reference, accountId]) => reference && accountId !== DONT_IMPORT,
              ),
            ),
          },
          parseConfig,
        },
        importProfile,
      );
      effectiveMappingRef.current = effectiveMapping;

      const interpreted = await interpretStatementDrafts(
        csvFile,
        parseConfig,
        statementMapping(effectiveMapping, importProfile),
        {
          parsedRows: parsed.rows,
          headers: parsed.headers,
          fieldMappings: effectiveMapping.fieldMappings,
          accountMappings: choices,
          defaultCurrency: parseConfig.defaultCurrency,
          defaultAccountId: "",
          validAccountIds: new Set(accounts.map((account) => account.id)),
          accountTypeById,
        },
        current.importer,
      );
      const drafts = interpreted.filter((draft) => draft.accountId !== DONT_IMPORT);
      if (drafts.length === 0) {
        dispatch({
          type: "INIT_ERROR",
          payload: { key: "ai:importSessionErrors.noActivities" },
        });
        return;
      }

      const activitiesToValidate = buildActivitiesToValidate(drafts, parseConfig.defaultCurrency);
      const candidates = importProfile.assetResolutionEnabled
        ? drafts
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

      dispatch({
        type: "INIT_OK",
        payload: { drafts: nextDrafts, assetPreviewItems: preview, importProfile },
      });
    } catch (err) {
      dispatch({ type: "INIT_ERROR", payload: initError(err) });
    }
  }, []);

  // Once per mapping: open the file, and read it unless an account it names
  // still has to be chosen.
  const initializedRef = useRef(false);
  useEffect(() => {
    if (initializedRef.current) return;
    if (!mapping) return;
    initializedRef.current = true;

    // If the tool result already says submitted, short-circuit.
    if (submittedFromResult) {
      dispatch({ type: "SUBMITTED", payload: submittedCountFromResult ?? 0 });
      return;
    }

    (async () => {
      try {
        if (!mapping.csvContent) {
          dispatch({ type: "INIT_ERROR", payload: { key: "ai:importSessionErrors.missingCsv" } });
          return;
        }

        // The tool already moved skipTopRows to the row holding the mapped headers.
        const parseConfig = normalizeParseConfig(mapping.parseConfig);
        const csvFile = csvStringAsFile(mapping.csvContent);
        const parsed = await parseStatement(csvFile, parseConfig);
        if (parsed.rows.length === 0) {
          dispatch({ type: "INIT_ERROR", payload: { key: "ai:importSessionErrors.emptyCsv" } });
          return;
        }

        // Read here, not from the tool's result: account numbers match the
        // file's accounts, and the model never sees them.
        const accounts = (
          await queryClient.fetchQuery({
            queryKey: [QueryKeys.ACCOUNTS, false],
            queryFn: () => getAccounts(false),
          })
        ).filter((account) => account.isActive);

        const accountColumn = fileFieldMappings(mapping, parsed, DEFAULT_ACTIVITY_IMPORT_PROFILE)[
          ImportFormat.ACCOUNT
        ];
        fileRef.current = { csvFile, parsed, parseConfig, accountColumn, accounts };

        // The model's account, else the saved mapping's, else the only one.
        const defaultAccountId =
          [mapping.accountId, mapping.appliedMapping.accountId].find((id) =>
            accounts.some((account) => account.id === id),
          ) ?? (accounts.length === 1 ? accounts[0].id : "");
        const fileAccounts = readFileAccounts(parsed.rows, parsed.headers, accountColumn);
        const accountChoices = matchFileAccounts(
          fileAccounts,
          accounts,
          mapping.appliedMapping.accountMappings ?? {},
          defaultAccountId,
        );
        dispatch({
          type: "FILE_OPENED",
          payload: { fileAccounts, accountChoices, accountTypeById: accountTypes(accounts) },
        });

        if (accountsChosen(fileAccounts, accountChoices)) await readFile(accountChoices);
        else dispatch({ type: "CHOOSE_ACCOUNTS" });
      } catch (err) {
        dispatch({ type: "INIT_ERROR", payload: initError(err) });
      }
    })();
  }, [mapping, submittedFromResult, submittedCountFromResult, queryClient, readFile]);

  const chooseAccounts = useCallback(
    (choices: AccountChoices) => void readFile(choices),
    [readFile],
  );
  const changeAccounts = useCallback(() => dispatch({ type: "CHOOSE_ACCOUNTS" }), []);
  const keepAccounts = useCallback(() => dispatch({ type: "KEEP_ACCOUNTS" }), []);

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
      // It goes to the account the import was for, if any rows went there.
      const importedInto = chosenAccountIds(state.accountChoices);
      const templateAccountId =
        importedInto.length === 1
          ? importedInto[0]
          : importedInto.find((id) => id === current.accountId);
      const importerTemplateId = current.importer && templateForImporter(current.importer);
      if (templateAccountId && importerTemplateId) {
        try {
          await linkAccountTemplate(templateAccountId, importerTemplateId, ImportType.ACTIVITY);
        } catch (err) {
          logger.error("Failed to link the importer's template:", err);
        }
      } else if (templateAccountId && effectiveMappingRef.current) {
        try {
          const accountName =
            fileRef.current?.accounts.find((a) => a.id === templateAccountId)?.name ?? "";
          await saveAccountImportMapping({
            ...effectiveMappingRef.current,
            accountId: templateAccountId,
            name: effectiveMappingRef.current.name || `AI Import — ${accountName}`.trim(),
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
    state.accountChoices,
    state.assetPreviewItems,
    state.createdAssetIdsByKey,
    state.accountTypeById,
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
    fileAccounts: state.fileAccounts,
    accountChoices: state.accountChoices,
    chooseAccounts,
    changeAccounts,
    keepAccounts,
    assetPreviewItems: state.assetPreviewItems,
    importProfile: state.importProfile,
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
