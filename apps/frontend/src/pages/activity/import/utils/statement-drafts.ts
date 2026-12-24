import { interpretStatement } from "@/adapters";
import { ImportFormat } from "@/lib/constants";
import type {
  InterpretedActivity,
  InterpretedStatement,
  InterpretStatementRequest,
  ParseConfig,
  StatementMapping,
} from "@/lib/types";
import type { DraftActivity } from "../context";
import { buildImportAssetCandidateKey } from "./asset-review-utils";
import {
  hasExpenseReversalInference,
  inferExpenseReversalBoundary,
  validateDraft,
} from "./draft-utils";
import { getMappedColumnValue } from "./numeric-format";

/** What review adds to the interpreter's rows: accounts, currency, validation. */
export interface StatementDraftContext {
  /** The table the mapping step showed; each draft keeps its source row. */
  parsedRows: string[][];
  headers: string[];
  fieldMappings: Record<string, string | string[]>;
  accountMappings: Record<string, string>;
  defaultCurrency: string;
  defaultAccountId: string;
  validAccountIds?: Set<string>;
  accountTypeById?: Map<string, string>;
  /**
   * In a file naming several accounts, leave the rows of one that matches no
   * account without one, for the user to choose in review. The import wizard
   * asks for these before it builds drafts.
   */
  leaveUnmatchedAccounts?: boolean;
}

const orUndefined = <T>(value: T | null): T | undefined => value ?? undefined;

/** The user's timezone, so dates without one read as the user's local day. */
function clientTimezone(): string | undefined {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || undefined;
  } catch {
    return undefined;
  }
}

export function buildInterpretStatementRequest(
  parseConfig: ParseConfig,
  mapping: StatementMapping,
  importer?: string,
): InterpretStatementRequest {
  return { parseConfig, mapping, timezone: clientTimezone(), ...(importer ? { importer } : {}) };
}

/**
 * Resolves a row's account as the import wizard always has: the mapping for
 * "no account", else the default, unless the row's account cell maps to an
 * account or names a valid one.
 */
function resolveAccountId(rawAccount: string | undefined, context: StatementDraftContext): string {
  const { accountMappings, defaultAccountId, validAccountIds } = context;
  const fallback = accountMappings[""] || defaultAccountId;
  const reference = rawAccount?.trim();
  if (!reference) return fallback;
  const mapped = accountMappings[reference] ?? accountMappings[reference.toLowerCase()];
  if (mapped) return mapped;
  if (!validAccountIds || validAccountIds.has(reference)) return reference;
  return context.leaveUnmatchedAccounts ? "" : fallback;
}

function toDraft(
  activity: InterpretedActivity,
  context: StatementDraftContext,
  headerIndex: Record<string, number>,
  correctionOf: string | undefined,
  typeInFile: string | undefined,
): DraftActivity {
  const rawRow = context.parsedRows[activity.sourceRow] ?? [];
  const activityType = orUndefined(activity.activityType);
  const subtype = orUndefined(activity.subtype);
  const symbol = orUndefined(activity.symbol);
  const isin = orUndefined(activity.isin);
  const instrumentType = orUndefined(activity.instrumentType);
  const quoteMode = orUndefined(activity.quoteMode);
  const quoteCcy = orUndefined(activity.quoteCcy);
  const exchangeMic = orUndefined(activity.exchangeMic);
  const fileCurrency = orUndefined(activity.currency);
  const accountId = resolveAccountId(orUndefined(activity.accountId), context);

  // Credit boundaries depend on the resolved account, so they're inferred here.
  const rawType = getMappedColumnValue(
    rawRow,
    headerIndex,
    context.fieldMappings[ImportFormat.ACTIVITY_TYPE],
  );
  const rawSubtype = getMappedColumnValue(
    rawRow,
    headerIndex,
    context.fieldMappings[ImportFormat.SUBTYPE],
  );
  const isTransfer = activityType === "TRANSFER_IN" || activityType === "TRANSFER_OUT";
  const isExternal = isTransfer
    ? orUndefined(activity.isExternal)
    : inferExpenseReversalBoundary(
        activityType,
        subtype,
        context.accountTypeById?.get(accountId),
        rawType,
        rawSubtype,
      );

  const draft: Partial<DraftActivity> = {
    rowIndex: activity.sourceRow,
    rawRow,
    activityDate: activity.date,
    activityType,
    symbol,
    isin,
    exchangeMic,
    symbolName: orUndefined(activity.symbolName),
    quoteCcy,
    instrumentType,
    quoteMode,
    providerId: orUndefined(activity.providerId),
    providerSymbol: orUndefined(activity.providerSymbol),
    assetCandidateKey:
      symbol && activityType
        ? buildImportAssetCandidateKey({
            accountId,
            symbol,
            instrumentType,
            quoteMode,
            quoteCcy: quoteCcy || fileCurrency,
            exchangeMic,
            isin,
          })
        : undefined,
    quantity: orUndefined(activity.quantity),
    unitPrice: orUndefined(activity.unitPrice),
    amount: orUndefined(activity.amount),
    currency: fileCurrency || context.defaultCurrency,
    currencySource: fileCurrency ? "csv" : "default",
    fee: orUndefined(activity.fee),
    tax: orUndefined(activity.tax),
    fxRate: orUndefined(activity.fxRate),
    subtype,
    isExternal,
    boundaryInference: hasExpenseReversalInference(activityType, subtype, rawType, rawSubtype)
      ? "expense-reversal"
      : undefined,
    accountId,
    description: orUndefined(activity.description),
    payee: orUndefined(activity.payee),
    comment: orUndefined(activity.comment),
    sourceRecordId: orUndefined(activity.sourceRecordId),
    correctionOf,
    typeInFile,
    isEdited: false,
  };

  const validation = validateDraft(draft, context.accountTypeById);
  return {
    ...draft,
    status: validation.status,
    errors: validation.errors,
    localErrorMessages: validation.localErrorMessages,
    warnings: validation.warnings,
  } as DraftActivity;
}

/** Review drafts for the rows the interpreter returned, in source order. */
export function draftsFromStatement(
  statement: InterpretedStatement,
  context: StatementDraftContext,
): DraftActivity[] {
  const headerIndex: Record<string, number> = {};
  context.headers.forEach((header, index) => {
    headerIndex[header] = index;
  });
  const corrections = new Map<number, string>();
  const typesInFile = new Map<number, string>();
  for (const diagnostic of statement.diagnostics) {
    if (diagnostic.kind === "correction") {
      corrections.set(diagnostic.sourceRow, diagnostic.correctedId);
    } else if (diagnostic.kind === "unknownType" && diagnostic.raw.trim()) {
      typesInFile.set(diagnostic.sourceRow, diagnostic.raw.trim());
    }
  }
  // The only account a file names is the one the import is for.
  const accountsInFile = new Set(
    statement.activities.map((activity) => activity.accountId?.trim()).filter(Boolean),
  );
  const draftContext = {
    ...context,
    leaveUnmatchedAccounts: context.leaveUnmatchedAccounts && accountsInFile.size > 1,
  };
  return statement.activities.map((activity) =>
    toDraft(
      activity,
      draftContext,
      headerIndex,
      corrections.get(activity.sourceRow),
      typesInFile.get(activity.sourceRow),
    ),
  );
}

/**
 * Interprets the file with the mapping, or with a built-in importer when one
 * is named, and builds review drafts.
 */
export async function interpretStatementDrafts(
  file: File,
  parseConfig: ParseConfig,
  mapping: StatementMapping,
  context: StatementDraftContext,
  importer?: string,
): Promise<DraftActivity[]> {
  const request = buildInterpretStatementRequest(parseConfig, mapping, importer);
  const statement = await interpretStatement(file, request);
  return draftsFromStatement(statement, context);
}
