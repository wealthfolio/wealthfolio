import englishActivity from "@/i18n/locales/en/activity.json";
import type { LocalDraftErrorMessages } from "./draft-validation-messages";
import {
  ACTIVITY_SUBTYPES,
  AccountType,
  ActivityType,
  ImportFormat,
  POSITION_INTENT_ALIASES,
} from "@/lib/constants";
import { canonicalizeActivitySubtype, shouldResolveImportAsset } from "@/lib/activity-utils";
import type { ActivityImport } from "@/lib/types";
import { type DateOrder, detectDateOrder, tryParseDate } from "@/lib/utils";
import { isValid, parse, parseISO } from "date-fns";
import { findMappedActivityType } from "./activity-type-mapping";
import { getDateFnsPattern } from "./date-format-options";
import { analyzeMappedNumericColumns, getMappedColumnValue } from "./numeric-format";
import { normalizeInstrumentType, splitInstrumentPrefixedSymbol } from "./instrument-type";
import { buildImportAssetCandidateKey } from "./asset-review-utils";
import { isinFallbackSymbol } from "./validation-utils";
import {
  parseNumericValue,
  parseSignedNumericValue,
  hasPositiveValue,
  hasNonZeroValue,
  resolveCashActivityFields,
} from "./review-draft-utils";
import type { DraftActivity, DraftActivityStatus } from "../context";
import {
  getAllowedActivityTypesForAccountType,
  isTransactionImportProfile,
  type ActivityImportProfile,
} from "./activity-import-profile";

// ---------------------------------------------------------------------------
// Skip sentinel — used in activity mappings to exclude rows from import
// ---------------------------------------------------------------------------

/** Sentinel value for activity types the user chooses to skip during import. */
export const ACTIVITY_SKIP = "_SKIP_";
const IMPORTABLE_ACTIVITY_TYPES = new Set<string>(
  Object.values(ActivityType).filter((type) => type !== ActivityType.UNKNOWN),
);

// ---------------------------------------------------------------------------
// Fallback-column helpers — support `string | string[]` in fieldMappings
// ---------------------------------------------------------------------------

/** Return the first (primary) header name, or undefined. */
export function primaryHeader(value: string | string[] | undefined): string | undefined {
  if (!value) return undefined;
  return Array.isArray(value) ? value[0] : value;
}

/** True when at least one listed header exists in `headers`. */
export function isFieldMapped(value: string | string[] | undefined, headers: string[]): boolean {
  if (!value) return false;
  if (Array.isArray(value)) return value.some((h) => headers.includes(h));
  return headers.includes(value);
}

export function mergeIssueMaps(
  current: Record<string, string[]>,
  incoming: Record<string, string[]>,
): Record<string, string[]> {
  const merged: Record<string, string[]> = { ...current };
  for (const [key, messages] of Object.entries(incoming)) {
    const existing = merged[key] ?? [];
    const next = [...existing];
    for (const message of messages) {
      if (!next.includes(message)) {
        next.push(message);
      }
    }
    merged[key] = next;
  }
  return merged;
}

export function hasDuplicateWarning(draft: DraftActivity): boolean {
  const hasDuplicateLineNumber = typeof draft.duplicateOfLineNumber === "number";
  return Boolean(
    draft.duplicateOfId || hasDuplicateLineNumber || draft.warnings?._duplicate?.length,
  );
}

function defaultCreditBoundary(
  activityType: string | undefined,
  subtype: string | undefined,
): boolean | undefined {
  if (activityType?.trim().toUpperCase() !== ActivityType.CREDIT) {
    return undefined;
  }

  const canonicalSubtype = canonicalizeActivitySubtype(activityType, subtype?.trim());
  return canonicalSubtype === ACTIVITY_SUBTYPES.BONUS ? true : undefined;
}

function hasExpenseReversalInference(
  activityType: string | undefined,
  subtype: string | undefined,
  rawType?: string,
  rawSubtype?: string,
): boolean {
  if (activityType?.trim().toUpperCase() !== ActivityType.CREDIT) return false;

  const canonicalSubtype = canonicalizeActivitySubtype(activityType, subtype?.trim());
  return (
    canonicalSubtype === ACTIVITY_SUBTYPES.REIMBURSEMENT ||
    [rawType, rawSubtype].some((label) =>
      EXTERNAL_EXPENSE_REVERSAL_LABELS.has(normalizeSignAwareActivityLabel(label)),
    )
  );
}

export function inferExpenseReversalBoundary(
  activityType: string | undefined,
  subtype: string | undefined,
  accountType: string | undefined,
  rawType?: string,
  rawSubtype?: string,
): boolean | undefined {
  if (activityType?.trim().toUpperCase() !== ActivityType.CREDIT) {
    return undefined;
  }

  const defaultBoundary = defaultCreditBoundary(activityType, subtype);
  if (defaultBoundary !== undefined) return defaultBoundary;
  if (accountType !== AccountType.CASH) {
    return undefined;
  }

  return hasExpenseReversalInference(activityType, subtype, rawType, rawSubtype) ? true : undefined;
}

export function reconcileExpenseReversalBoundary(
  currentDraft: DraftActivity,
  updates: Partial<DraftActivity>,
  accountTypeById: ReadonlyMap<string, AccountType>,
): Partial<DraftActivity> {
  const changesBoundaryInputs = ["accountId", "activityType", "subtype"].some(
    (field) => field in updates,
  );
  if (!changesBoundaryInputs || "isExternal" in updates) {
    return updates;
  }
  if (currentDraft.isExternal === false) {
    return updates;
  }

  const mergedDraft = { ...currentDraft, ...updates };
  const currentIsCredit = currentDraft.activityType?.trim().toUpperCase() === ActivityType.CREDIT;
  const mergedIsCredit = mergedDraft.activityType?.trim().toUpperCase() === ActivityType.CREDIT;
  if (!currentIsCredit && !mergedIsCredit) {
    return updates;
  }

  let boundaryInference = currentDraft.boundaryInference;
  if (
    boundaryInference === undefined &&
    currentIsCredit &&
    canonicalizeActivitySubtype(currentDraft.activityType, currentDraft.subtype?.trim()) ===
      ACTIVITY_SUBTYPES.REIMBURSEMENT
  ) {
    boundaryInference = "expense-reversal";
  }

  if ("activityType" in updates && !mergedIsCredit) {
    boundaryInference = undefined;
  }
  if ("subtype" in updates) {
    boundaryInference =
      mergedIsCredit &&
      canonicalizeActivitySubtype(mergedDraft.activityType, mergedDraft.subtype?.trim()) ===
        ACTIVITY_SUBTYPES.REIMBURSEMENT
        ? "expense-reversal"
        : undefined;
  }

  const isExternal =
    defaultCreditBoundary(mergedDraft.activityType, mergedDraft.subtype) ??
    (mergedIsCredit &&
    boundaryInference === "expense-reversal" &&
    accountTypeById.get(mergedDraft.accountId) === AccountType.CASH
      ? true
      : undefined);
  const reconciled: Partial<DraftActivity> = {
    ...updates,
    isExternal,
  };
  if (boundaryInference !== currentDraft.boundaryInference) {
    reconciled.boundaryInference = boundaryInference;
  }
  return reconciled;
}

/**
 * Schwab dates some rows "09/16/2026 as of 09/15/2026": the date the row
 * posted, then the date it took effect. The posting date is the one read.
 */
const AS_OF_SUFFIX_RE = /\s+as\s+of\b.*$/i;

/**
 * Parse a date value using the configured format (priority) then auto-detection fallback.
 * Returns a full ISO datetime string preserving any time component from the source.
 */
export function parseDateValue(
  value: string | undefined,
  dateFormat: string,
  order?: DateOrder,
): string {
  if (!value || value.trim() === "") return "";

  const trimmed = value.trim();
  const dateText = trimmed.replace(AS_OF_SUFFIX_RE, "");

  // 1. If user specified a format, try it first
  const pattern = getDateFnsPattern(dateFormat);
  if (pattern) {
    try {
      const parsed = parse(dateText, pattern, new Date());
      if (isValid(parsed)) return parsed.toISOString();
    } catch {
      // fall through to auto-detection
    }
  }

  // 2. For ISO8601 preset, try parseISO directly
  if (dateFormat === "ISO8601") {
    try {
      const parsed = parseISO(dateText);
      if (isValid(parsed)) return parsed.toISOString();
    } catch {
      // fall through
    }
  }

  // 3. Auto-detection fallback (handles 80+ formats)
  const autoDetected = tryParseDate(dateText, order);
  if (autoDetected) return autoDetected.toISOString();

  // 4. Return as-is if nothing works (will surface as validation error)
  return trimmed;
}

/**
 * Map a CSV activity type value to a Wealthfolio activity type.
 * Returns only explicit user/template mappings.
 */
export function mapActivityType(
  csvValue: string | undefined,
  activityMappings: Record<string, string[]>,
): string | undefined {
  if (!csvValue) return undefined;
  return findMappedActivityType(csvValue, activityMappings) ?? undefined;
}

const SIGNED_FX_TRANSFER_LABELS = new Set([
  "FXEXCHANGE",
  "FXCONVERSION",
  "CURRENCYEXCHANGE",
  "CURRENCYCONVERSION",
  "FOREIGNEXCHANGE",
  "FOREIGNEXCHANGECONVERSION",
]);

const SIGNED_CASH_MOVEMENT_LABELS = new Set(["TRANSFER", "TRANSFERTF", "MONEYMOVEMENT"]);

const SIGNED_SECURITY_TRANSFER_LABELS = new Set(["INTERNALSECURITYTRANSFER"]);

const REIMBURSEMENT_LABELS = new Set([
  "REIMBURSEMENT",
  "REIMBURSED",
  "REIMBURSE",
  "EXPENSEREIMBURSEMENT",
]);

const REFUND_LABELS = new Set([
  "REFUND",
  "RETURN",
  "REVERSAL",
  "STATEMENTCREDIT",
  "CREDITADJUSTMENT",
  "MERCHANTREFUND",
  "PURCHASEREFUND",
  "PURCHASERETURN",
]);

const REBATE_LABELS = new Set(["REBATE", "CASHBACK", "REWARDS"]);
const EXTERNAL_EXPENSE_REVERSAL_LABELS = new Set([
  ...REIMBURSEMENT_LABELS,
  "MERCHANTREFUND",
  "PURCHASEREFUND",
  "PURCHASERETURN",
  "CASHBACK",
]);

function normalizeSignAwareActivityLabel(value: string | undefined): string {
  return (
    value
      ?.trim()
      .toUpperCase()
      .replace(/[\s_-]+/g, "") ?? ""
  );
}

function inferSignedFxTransferType(
  csvValue: string | undefined,
  signedAmount: string | undefined,
): typeof ActivityType.TRANSFER_IN | typeof ActivityType.TRANSFER_OUT | undefined {
  if (!SIGNED_FX_TRANSFER_LABELS.has(normalizeSignAwareActivityLabel(csvValue))) {
    return undefined;
  }

  if (signedAmount == null) return undefined;
  const amount = Number(signedAmount);
  if (!Number.isFinite(amount) || amount === 0) return undefined;

  return amount < 0 ? ActivityType.TRANSFER_OUT : ActivityType.TRANSFER_IN;
}

function signedDirection(value: string | undefined): "positive" | "negative" | undefined {
  if (value == null) return undefined;
  const amount = Number(value);
  if (!Number.isFinite(amount) || amount === 0) return undefined;
  return amount < 0 ? "negative" : "positive";
}

const BUY_POSITION_INTENT_ALIASES = [
  ...POSITION_INTENT_ALIASES[ActivityType.BUY][ACTIVITY_SUBTYPES.POSITION_OPEN],
  ...POSITION_INTENT_ALIASES[ActivityType.BUY][ACTIVITY_SUBTYPES.POSITION_CLOSE],
] as readonly string[];
const SELL_POSITION_INTENT_ALIASES = [
  ...POSITION_INTENT_ALIASES[ActivityType.SELL][ACTIVITY_SUBTYPES.POSITION_OPEN],
  ...POSITION_INTENT_ALIASES[ActivityType.SELL][ACTIVITY_SUBTYPES.POSITION_CLOSE],
] as readonly string[];

function inferTradeTypeFromPositionIntentSubtype(
  subtypeValue: string | undefined,
): typeof ActivityType.BUY | typeof ActivityType.SELL | undefined {
  const subtype = normalizeSignAwareActivityLabel(subtypeValue);
  if (BUY_POSITION_INTENT_ALIASES.includes(subtype)) {
    return ActivityType.BUY;
  }
  if (SELL_POSITION_INTENT_ALIASES.includes(subtype)) {
    return ActivityType.SELL;
  }
  return undefined;
}

function inferSignedTradeType(
  csvValue: string | undefined,
  subtypeValue: string | undefined,
  signedQuantity: string | undefined,
  signedAmount: string | undefined,
): typeof ActivityType.BUY | typeof ActivityType.SELL | undefined {
  if (normalizeSignAwareActivityLabel(csvValue) !== "TRADE") {
    return undefined;
  }

  const subtype = normalizeSignAwareActivityLabel(subtypeValue);
  if (subtype === "BUY" || subtype === "DRIP") return ActivityType.BUY;
  if (subtype === "SELL") return ActivityType.SELL;
  const positionIntentType = inferTradeTypeFromPositionIntentSubtype(subtypeValue);
  if (positionIntentType) return positionIntentType;

  const quantityDirection = signedDirection(signedQuantity);
  if (quantityDirection) {
    return quantityDirection === "negative" ? ActivityType.SELL : ActivityType.BUY;
  }

  const amountDirection = signedDirection(signedAmount);
  if (!amountDirection) return undefined;
  return amountDirection === "positive" ? ActivityType.SELL : ActivityType.BUY;
}

function inferSignedCashMovementType(
  csvValue: string | undefined,
  signedAmount: string | undefined,
  mappedActivityType: string | undefined,
): typeof ActivityType.DEPOSIT | typeof ActivityType.WITHDRAWAL | undefined {
  if (!SIGNED_CASH_MOVEMENT_LABELS.has(normalizeSignAwareActivityLabel(csvValue))) {
    return undefined;
  }
  if (
    mappedActivityType !== ActivityType.DEPOSIT &&
    mappedActivityType !== ActivityType.WITHDRAWAL
  ) {
    return undefined;
  }

  const direction = signedDirection(signedAmount);
  if (!direction) return undefined;
  return direction === "negative" ? ActivityType.WITHDRAWAL : ActivityType.DEPOSIT;
}

function inferSignedSecurityTransferType(
  csvValue: string | undefined,
  signedQuantity: string | undefined,
  signedAmount: string | undefined,
): typeof ActivityType.TRANSFER_IN | typeof ActivityType.TRANSFER_OUT | undefined {
  if (!SIGNED_SECURITY_TRANSFER_LABELS.has(normalizeSignAwareActivityLabel(csvValue))) {
    return undefined;
  }

  const direction = signedDirection(signedQuantity) ?? signedDirection(signedAmount);
  if (!direction) return undefined;
  return direction === "negative" ? ActivityType.TRANSFER_OUT : ActivityType.TRANSFER_IN;
}

/**
 * Map a CSV symbol to a resolved symbol, optionally with exchange MIC and name metadata
 */
export function mapSymbol(
  csvSymbol: string | undefined,
  symbolMappings: Record<string, string>,
  symbolMappingMeta?: Record<
    string,
    {
      exchangeMic?: string;
      symbolName?: string;
      quoteCcy?: string;
      instrumentType?: string;
      quoteMode?: string;
      providerId?: string;
      providerSymbol?: string;
    }
  >,
): {
  symbol: string | undefined;
  exchangeMic?: string;
  symbolName?: string;
  quoteCcy?: string;
  instrumentType?: string;
  quoteMode?: string;
  providerId?: string;
  providerSymbol?: string;
} {
  if (!csvSymbol) return { symbol: undefined };

  const trimmed = csvSymbol.trim();
  const symbol = symbolMappings[trimmed] || trimmed;
  const meta = symbolMappingMeta?.[trimmed];
  return {
    symbol,
    exchangeMic: meta?.exchangeMic,
    symbolName: meta?.symbolName,
    quoteCcy: meta?.quoteCcy,
    instrumentType: meta?.instrumentType,
    quoteMode: meta?.quoteMode,
    providerId: meta?.providerId,
    providerSymbol: meta?.providerSymbol,
  };
}

/**
 * Validate a draft activity and return errors/warnings
 */
export function validateDraft(
  draft: Partial<DraftActivity>,
  accountTypeById?: Map<string, string>,
): {
  status: DraftActivityStatus;
  errors: Record<string, string[]>;
  localErrorMessages: LocalDraftErrorMessages;
  warnings: Record<string, string[]>;
} {
  const errors: Record<string, string[]> = {};
  const warnings: Record<string, string[]> = {};
  const localKeys = new Map<string, string>();
  const localMessage = (
    key: `activity:validation.${keyof typeof englishActivity.validation}`,
  ): string => {
    const name = key.slice(
      "activity:validation.".length,
    ) as keyof typeof englishActivity.validation;
    const message = englishActivity.validation[name];
    localKeys.set(message, key);
    return message;
  };

  const activityType = draft.activityType?.toUpperCase();
  const subtype = draft.subtype?.trim().toUpperCase();

  // Required field validation
  if (!draft.activityDate) {
    errors.activityDate = [localMessage("activity:validation.date_is_required")];
  } else {
    // A cell no format could read stays raw text; a grid edit stores a Date.
    const date = draft.activityDate as string | Date;
    if (!isValid(typeof date === "string" ? parseISO(date) : date)) {
      errors.activityDate = [localMessage("activity:validation.date_not_recognized")];
    }
  }

  if (!draft.activityType) {
    errors.activityType = [localMessage("activity:validation.activity_type_is_required")];
  } else if (!IMPORTABLE_ACTIVITY_TYPES.has(draft.activityType.toUpperCase() as ActivityType)) {
    errors.activityType = [localMessage("activity:validation.map_type")];
  }

  // SPLIT is a ratio event — currency is not meaningful
  if (!draft.currency && activityType !== ActivityType.SPLIT) {
    errors.currency = [localMessage("activity:validation.currency_is_required")];
  }

  if (!draft.accountId) {
    errors.accountId = [localMessage("activity:validation.account_is_required")];
  }

  const accountType = draft.accountId ? accountTypeById?.get(draft.accountId) : undefined;
  const allowedActivityTypes = new Set(getAllowedActivityTypesForAccountType(accountType));
  if (
    accountType === AccountType.CREDIT_CARD &&
    activityType &&
    !allowedActivityTypes.has(activityType as ActivityType)
  ) {
    errors.activityType = [
      ...(errors.activityType ?? []),
      localMessage("activity:validation.credit_card_types"),
    ];
  }

  // Trade activities (BUY/SELL)
  if (activityType === ActivityType.BUY || activityType === ActivityType.SELL) {
    if (!draft.symbol) {
      errors.symbol = [localMessage("activity:validation.symbol_is_required_for_trade_activities")];
    }
    if (!hasPositiveValue(draft.quantity)) {
      errors.quantity = [localMessage("activity:validation.quantity_must_be_greater_than_0")];
    }
    if (!hasPositiveValue(draft.unitPrice)) {
      errors.unitPrice = [localMessage("activity:validation.unit_price_must_be_greater_than_0")];
    }
  }

  // DIVIDEND validation
  if (activityType === ActivityType.DIVIDEND) {
    if (subtype === ACTIVITY_SUBTYPES.DRIP) {
      // DRIP: cash dividend → reinvested as BUY of same ticker
      // Needs: symbol, quantity, and either amount or unit price.
      if (!draft.symbol) {
        errors.symbol = [localMessage("activity:validation.symbol_is_required_for_drip_dividends")];
      }
      if (!hasPositiveValue(draft.quantity)) {
        errors.quantity = [
          localMessage("activity:validation.quantity_is_required_for_drip_shares_received"),
        ];
      }
      if (!hasNonZeroValue(draft.amount) && !hasPositiveValue(draft.unitPrice)) {
        errors.unitPrice = [
          localMessage(
            "activity:validation.either_amount_or_unit_price_is_required_for_drip_dividends",
          ),
        ];
      }
    } else if (subtype === ACTIVITY_SUBTYPES.DIVIDEND_IN_KIND) {
      // DIVIDEND_IN_KIND: dividend paid as additional units of the same asset
      // Needs: symbol, quantity, and either amount or unit price.
      if (!draft.symbol) {
        errors.symbol = [
          localMessage("activity:validation.symbol_is_required_for_dividend_in_kind_activities"),
        ];
      }
      if (!hasPositiveValue(draft.quantity)) {
        errors.quantity = [
          localMessage(
            "activity:validation.quantity_is_required_for_dividend_in_kind_shares_received",
          ),
        ];
      }
      if (!hasNonZeroValue(draft.amount) && !hasPositiveValue(draft.unitPrice)) {
        errors.unitPrice = [
          localMessage(
            "activity:validation.either_amount_or_unit_price_is_required_for_dividend_in_kind",
          ),
        ];
      }
    } else {
      // Regular cash dividend - amount is required
      if (!hasNonZeroValue(draft.amount)) {
        errors.amount = [
          localMessage("activity:validation.amount_is_required_for_dividend_activities"),
        ];
      }
    }
  }

  // INTEREST validation
  if (activityType === ActivityType.INTEREST) {
    // STAKING_REWARD - needs quantity (tokens received) and may have unit price
    if (subtype === ACTIVITY_SUBTYPES.STAKING_REWARD) {
      if (!draft.symbol) {
        errors.symbol = [
          localMessage("activity:validation.symbol_is_required_for_staking_rewards"),
        ];
      }
      if (!hasPositiveValue(draft.quantity)) {
        errors.quantity = [
          localMessage(
            "activity:validation.quantity_is_required_for_staking_rewards_tokens_received",
          ),
        ];
      }
      if (!hasNonZeroValue(draft.amount) && !hasPositiveValue(draft.unitPrice)) {
        errors.unitPrice = [
          localMessage(
            "activity:validation.either_amount_or_unit_price_is_required_for_staking_rewards",
          ),
        ];
      }
    } else {
      // Regular interest - amount is required
      if (!hasNonZeroValue(draft.amount)) {
        errors.amount = [
          localMessage("activity:validation.amount_is_required_for_interest_activities"),
        ];
      }
    }
  }

  // DEPOSIT/WITHDRAWAL - amount is required
  if (activityType === ActivityType.DEPOSIT || activityType === ActivityType.WITHDRAWAL) {
    if (!hasNonZeroValue(draft.amount)) {
      errors.amount = [
        localMessage("activity:validation.amount_is_required_for_deposit_withdrawal_activities"),
      ];
    }
  }

  // FEE validation - either fee or amount required
  if (activityType === ActivityType.FEE) {
    const hasFee = hasPositiveValue(draft.fee);
    const hasAmount = hasPositiveValue(draft.amount);
    if (!hasFee && !hasAmount) {
      errors.fee = [localMessage("activity:validation.fee_or_amount")];
    }
  }

  // TAX validation - amount is required
  if (activityType === ActivityType.TAX) {
    const hasFee = hasPositiveValue(draft.fee);
    const hasAmount = hasPositiveValue(draft.amount);
    if (!hasFee && !hasAmount) {
      errors.amount = [localMessage("activity:validation.amount_or_fee")];
    }
  }

  // TRANSFER_IN/TRANSFER_OUT - amount or quantity required
  if (activityType === ActivityType.TRANSFER_IN || activityType === ActivityType.TRANSFER_OUT) {
    const hasAmount = hasPositiveValue(draft.amount);
    const hasQuantity = hasPositiveValue(draft.quantity);
    if (!hasAmount && !hasQuantity) {
      errors.amount = [localMessage("activity:validation.amount_or_quantity")];
    }
  }

  // SPLIT validation
  if (activityType === ActivityType.SPLIT) {
    if (!draft.symbol) {
      errors.symbol = [localMessage("activity:validation.symbol_is_required_for_split_activities")];
    }
    if (!hasPositiveValue(draft.amount)) {
      errors.amount = [
        localMessage("activity:validation.amount_split_ratio_must_be_greater_than_0"),
      ];
    }
  }

  // CREDIT validation
  if (activityType === ActivityType.CREDIT) {
    if (!hasNonZeroValue(draft.amount)) {
      errors.amount = [
        localMessage("activity:validation.amount_is_required_for_credit_activities"),
      ];
    }
  }

  // Determine status
  const hasErrors = Object.keys(errors).length > 0;
  const hasWarnings = Object.keys(warnings).length > 0;

  let status: DraftActivityStatus = "valid";
  if (hasErrors) {
    status = "error";
  } else if (hasWarnings) {
    status = "warning";
  }

  const localErrorMessages: LocalDraftErrorMessages = Object.fromEntries(
    Object.entries(errors).map(([field, messages]) => [
      field,
      messages.map((originalMessage) => ({
        key: localKeys.get(originalMessage)!,
        originalMessage,
      })),
    ]),
  );
  return { status, errors, warnings, localErrorMessages };
}
/**
 * Create DraftActivity objects from parsed CSV data and mapping
 */
export function createDraftActivities(
  parsedRows: string[][],
  headers: string[],
  mapping: {
    fieldMappings: Record<string, string | string[]>;
    activityMappings: Record<string, string[]>;
    symbolMappings: Record<string, string>;
    accountMappings: Record<string, string>;
    symbolMappingMeta?: Record<
      string,
      {
        exchangeMic?: string;
        symbolName?: string;
        quoteCcy?: string;
        instrumentType?: string;
        quoteMode?: string;
        providerId?: string;
        providerSymbol?: string;
      }
    >;
  },
  parseConfig: {
    dateFormat: string;
    decimalSeparator: string;
    thousandsSeparator: string;
    defaultCurrency: string;
  },
  defaultAccountId: string,
  validAccountIds?: Set<string>,
  accountTypeById?: Map<string, string>,
  options?: { importProfile?: ActivityImportProfile; skippedRowIndexes?: readonly number[] },
): DraftActivity[] {
  const { fieldMappings, activityMappings, symbolMappings, accountMappings, symbolMappingMeta } =
    mapping;
  const skippedRows = new Set(options?.skippedRowIndexes);
  const { dateFormat, decimalSeparator, thousandsSeparator, defaultCurrency } = parseConfig;

  // Create header index lookup
  const headerIndex: Record<string, number> = {};
  headers.forEach((header, idx) => {
    headerIndex[header] = idx;
  });

  // Get column value — supports fallback columns when mapping is an array
  const getColumnValue = (row: string[], field: ImportFormat): string | undefined => {
    return getMappedColumnValue(row, headerIndex, fieldMappings[field]);
  };
  // The statement's text and the payee's name as the file gives them: the
  // first nonblank cell of their columns, untrimmed. A mapped column with a
  // blank cell gives "", which the import tells apart from no column: its key
  // once hashed no text.
  const getSourceText = (
    row: string[],
    field: typeof ImportFormat.DESCRIPTION | typeof ImportFormat.PAYEE,
  ): string | undefined => {
    const textHeaders = [fieldMappings[field] ?? []].flat();
    if (textHeaders.length === 0) return undefined;
    const cell = textHeaders.map((header) => row[headerIndex[header]]).find((v) => v?.trim());
    // The parser ends records at "\n", so a CRLF file leaves its "\r" on the
    // last column: a line ending, not part of the text.
    return cell?.replace(/\r$/, "") ?? "";
  };
  const notesMapped = [fieldMappings[ImportFormat.NOTES] ?? []].flat().length > 0;
  const numericColumns = analyzeMappedNumericColumns(
    headers,
    parsedRows.filter(
      (row, rowIndex) =>
        !skippedRows.has(rowIndex) &&
        mapActivityType(getColumnValue(row, ImportFormat.ACTIVITY_TYPE), activityMappings) !==
          ACTIVITY_SKIP,
    ),
    fieldMappings,
    decimalSeparator,
    thousandsSeparator,
  );
  const decimalFor = (field: ImportFormat) =>
    numericColumns[field]?.decimalSeparator ?? decimalSeparator;

  // Numeric dates are ambiguous per row but usually not per column: one
  // "26/06/2026" among them fixes the day/month order for every other row.
  const dateOrder =
    dateFormat === "auto"
      ? (detectDateOrder(parsedRows.map((row) => getColumnValue(row, ImportFormat.DATE) ?? "")) ??
        undefined)
      : undefined;

  return parsedRows.flatMap((row, rowIndex): DraftActivity[] => {
    // Rows skipped in the mapping step are left out, keeping later rows' indexes
    if (skippedRows.has(rowIndex)) return [];

    // Extract raw values from CSV
    const rawDate = getColumnValue(row, ImportFormat.DATE);
    const rawType = getColumnValue(row, ImportFormat.ACTIVITY_TYPE);

    // Skip rows mapped to SKIP
    const preCheckType = mapActivityType(rawType, activityMappings);
    if (preCheckType === ACTIVITY_SKIP) return [];
    const ignoresAssetFields =
      options?.importProfile && isTransactionImportProfile(options.importProfile);
    const rawSymbol = ignoresAssetFields ? undefined : getColumnValue(row, ImportFormat.SYMBOL);
    const rawIsin = ignoresAssetFields ? undefined : getColumnValue(row, ImportFormat.ISIN);
    const rawQuantity = ignoresAssetFields ? undefined : getColumnValue(row, ImportFormat.QUANTITY);
    const rawUnitPrice = ignoresAssetFields
      ? undefined
      : getColumnValue(row, ImportFormat.UNIT_PRICE);
    const rawAmount = getColumnValue(row, ImportFormat.AMOUNT);
    const rawCurrency = getColumnValue(row, ImportFormat.CURRENCY);
    const rawFee = getColumnValue(row, ImportFormat.FEE);
    const rawTax = getColumnValue(row, ImportFormat.TAX);
    const description = getSourceText(row, ImportFormat.DESCRIPTION);
    const payee = getSourceText(row, ImportFormat.PAYEE);
    const rawNotes = getColumnValue(row, ImportFormat.NOTES);
    const rawAccount = getColumnValue(row, ImportFormat.ACCOUNT);
    const rawFxRate = getColumnValue(row, ImportFormat.FX_RATE);
    const rawSubtype = getColumnValue(row, ImportFormat.SUBTYPE);
    const rawInstrumentType = ignoresAssetFields
      ? undefined
      : getColumnValue(row, ImportFormat.INSTRUMENT_TYPE);

    // Parse and normalize values
    const activityDate = parseDateValue(rawDate, dateFormat, dateOrder);
    const signedAmount = parseSignedNumericValue(
      rawAmount,
      decimalFor(ImportFormat.AMOUNT),
      thousandsSeparator,
    );
    const signedQuantity = parseSignedNumericValue(
      rawQuantity,
      decimalFor(ImportFormat.QUANTITY),
      thousandsSeparator,
    );
    const mappedActivityType = mapActivityType(rawType, activityMappings);
    const signedTradeType = inferSignedTradeType(rawType, rawSubtype, signedQuantity, signedAmount);
    const rawTypePositionIntentType = inferTradeTypeFromPositionIntentSubtype(rawType);
    const signedFxTransferType = inferSignedFxTransferType(rawType, signedAmount);
    const signedCashMovementType = inferSignedCashMovementType(
      rawType,
      signedAmount,
      mappedActivityType,
    );
    const signedSecurityTransferType = inferSignedSecurityTransferType(
      rawType,
      signedQuantity,
      signedAmount,
    );
    const activityType =
      signedTradeType ??
      rawTypePositionIntentType ??
      signedFxTransferType ??
      signedCashMovementType ??
      signedSecurityTransferType ??
      mappedActivityType;
    const {
      symbol: mappedSymbol,
      exchangeMic: mappedExchangeMic,
      symbolName: mappedSymbolName,
      quoteCcy: mappedQuoteCcy,
      instrumentType: mappedInstrumentType,
      quoteMode: mappedQuoteMode,
      providerId: mappedProviderId,
      providerSymbol: mappedProviderSymbol,
    } = mapSymbol(rawSymbol, symbolMappings, symbolMappingMeta);

    // Parse typed symbol prefixes (e.g., "bond:US037833DU14")
    const { symbol: prefixParsedSymbol, instrumentType: prefixInstrumentType } =
      splitInstrumentPrefixedSymbol(mappedSymbol);

    const quantity = parseNumericValue(
      rawQuantity,
      decimalFor(ImportFormat.QUANTITY),
      thousandsSeparator,
    );
    const unitPrice = parseNumericValue(
      rawUnitPrice,
      decimalFor(ImportFormat.UNIT_PRICE),
      thousandsSeparator,
    );
    const hasNonzeroQuantityOrPrice = hasNonZeroValue(quantity) || hasNonZeroValue(unitPrice);

    // An unmapped Symbol that isn't a symbol, such as a fund name, resolves by the
    // row's valid ISIN and stays on as the asset's name. A type prefix still applies.
    const trimmedRawSymbol = rawSymbol?.trim();
    const isinSymbol =
      trimmedRawSymbol &&
      activityType &&
      shouldResolveImportAsset(
        activityType,
        rawSubtype,
        trimmedRawSymbol,
        hasNonzeroQuantityOrPrice,
      ) &&
      !symbolMappings[trimmedRawSymbol]
        ? isinFallbackSymbol(trimmedRawSymbol, rawIsin)
        : undefined;
    const symbol = isinSymbol ?? prefixParsedSymbol;
    const symbolName = mappedSymbolName ?? (isinSymbol ? prefixParsedSymbol : undefined);

    // Normalize instrument type: explicit CSV column > prefix > symbol mapping meta
    const normalizedCsvInstrumentType = normalizeInstrumentType(rawInstrumentType);
    const resolvedInstrumentType =
      normalizedCsvInstrumentType || prefixInstrumentType || mappedInstrumentType;
    let amount = parseNumericValue(rawAmount, decimalFor(ImportFormat.AMOUNT), thousandsSeparator);
    const rawCurrencyValue = rawCurrency?.trim();
    const currency = rawCurrencyValue || defaultCurrency;
    const currencySource = rawCurrencyValue ? "csv" : "default";
    const assetResolutionCurrency = rawCurrencyValue || undefined;
    const fee = parseNumericValue(rawFee, decimalFor(ImportFormat.FEE), thousandsSeparator);
    let tax = parseNumericValue(rawTax, decimalFor(ImportFormat.TAX), thousandsSeparator);
    // The statement's text and the user's notes are kept apart; neither seeds
    // the other.
    // A mapped notes column gives "" when blank, also as a fallback list, so
    // the import tells it apart from no column (its old key hashed no text).
    const comment = notesMapped ? (rawNotes?.trim() ?? "") : undefined;
    const fxRate = parseNumericValue(
      rawFxRate,
      decimalFor(ImportFormat.FX_RATE),
      thousandsSeparator,
    );
    const signedFxSubtype = signedFxTransferType
      ? normalizeSignAwareActivityLabel(rawType)
      : undefined;
    const rawTypePositionIntentSubtype = rawTypePositionIntentType ? rawType : undefined;
    const trimmedRawSubtype = rawSubtype?.trim();
    const normalizedSubtype = trimmedRawSubtype || rawTypePositionIntentSubtype || signedFxSubtype;
    const normalizedRawType = normalizeSignAwareActivityLabel(rawType);
    const normalizedRawSubtype = normalizeSignAwareActivityLabel(rawSubtype);
    const inferredCreditSubtype =
      activityType !== ActivityType.CREDIT
        ? undefined
        : REIMBURSEMENT_LABELS.has(normalizedRawType) ||
            REIMBURSEMENT_LABELS.has(normalizedRawSubtype)
          ? ACTIVITY_SUBTYPES.REIMBURSEMENT
          : REFUND_LABELS.has(normalizedRawType) || REFUND_LABELS.has(normalizedRawSubtype)
            ? ACTIVITY_SUBTYPES.REFUND
            : REBATE_LABELS.has(normalizedRawType) || REBATE_LABELS.has(normalizedRawSubtype)
              ? ACTIVITY_SUBTYPES.REBATE
              : undefined;
    const canonicalSubtype =
      normalizedSubtype && normalizedSubtype.toUpperCase() !== activityType
        ? canonicalizeActivitySubtype(activityType ?? "", normalizedSubtype)
        : undefined;
    const subtype = inferredCreditSubtype ?? canonicalSubtype;

    // Resolve account ID: use CSV account mapping, or fall back to default
    let accountId = accountMappings[""] || defaultAccountId;
    if (rawAccount?.trim()) {
      const rawAccountId = rawAccount.trim();
      const mappedAccount =
        accountMappings[rawAccountId] ?? accountMappings[rawAccountId.toLowerCase()];
      if (mappedAccount) {
        accountId = mappedAccount;
      } else if (!validAccountIds || validAccountIds.has(rawAccountId)) {
        accountId = rawAccountId;
      }
    }

    // For cash-like activities, some brokers (e.g. Schwab) put the dollar value
    // in the Quantity column instead of Amount.
    if (
      activityType === ActivityType.TAX &&
      !hasPositiveValue(amount) &&
      !hasPositiveValue(fee) &&
      hasPositiveValue(tax)
    ) {
      amount = tax;
      tax = undefined;
    }
    const resolved = resolveCashActivityFields(activityType, quantity, amount, unitPrice, subtype);

    // Infer boundary semantics for transfers and cash-account expense reversals.
    const isTransfer =
      activityType === ActivityType.TRANSFER_IN || activityType === ActivityType.TRANSFER_OUT;
    const accountType = accountTypeById?.get(accountId);
    const isExternal = isTransfer
      ? signedFxTransferType
        ? false
        : !rawType?.trim().toUpperCase().includes("INTERNAL")
      : inferExpenseReversalBoundary(activityType, subtype, accountType, rawType, rawSubtype);
    const boundaryInference = hasExpenseReversalInference(
      activityType,
      subtype,
      rawType,
      rawSubtype,
    )
      ? "expense-reversal"
      : undefined;

    // Create draft object
    const draft: Partial<DraftActivity> = {
      rowIndex,
      rawRow: row,
      activityDate,
      activityType,
      symbol,
      isin: rawIsin?.trim() || undefined,
      exchangeMic: mappedExchangeMic,
      symbolName,
      quoteCcy: mappedQuoteCcy,
      instrumentType: resolvedInstrumentType,
      quoteMode: mappedQuoteMode,
      providerId: mappedProviderId,
      providerSymbol: mappedProviderSymbol,
      assetCandidateKey:
        symbol && activityType
          ? buildImportAssetCandidateKey({
              accountId,
              symbol,
              instrumentType: resolvedInstrumentType,
              quoteMode: mappedQuoteMode,
              quoteCcy: mappedQuoteCcy || assetResolutionCurrency,
              exchangeMic: mappedExchangeMic,
              isin: rawIsin?.trim() || undefined,
            })
          : undefined,
      quantity: resolved.quantity,
      unitPrice,
      amount: resolved.amount,
      currency,
      currencySource,
      fee,
      tax,
      fxRate,
      subtype,
      isExternal,
      boundaryInference,
      accountId,
      payee,
      description,
      comment,
      isEdited: false,
    };

    // Validate and get status
    const validation = validateDraft(draft, accountTypeById);

    return [
      {
        ...draft,
        status: validation.status,
        errors: validation.errors,
        localErrorMessages: validation.localErrorMessages,
        warnings: validation.warnings,
      } as DraftActivity,
    ];
  });
}

export function draftToActivityImport(draft: DraftActivity): ActivityImport {
  const activityType = draft.activityType?.trim().toUpperCase();
  const subtype = canonicalizeActivitySubtype(draft.activityType ?? "", draft.subtype?.trim());
  const isTransfer =
    activityType === ActivityType.TRANSFER_IN || activityType === ActivityType.TRANSFER_OUT;
  const isCredit = activityType === ActivityType.CREDIT;

  return {
    id: undefined,
    accountId: draft.accountId,
    assetId: draft.assetId,
    currency: draft.currencySource === "default" ? "" : (draft.currency ?? ""),
    activityType: draft.activityType as ActivityImport["activityType"],
    date: draft.activityDate,
    symbol: draft.symbol ?? "",
    symbolName: draft.symbolName,
    amount: draft.amount,
    quantity: draft.quantity,
    unitPrice: draft.unitPrice,
    fee: draft.fee,
    tax: draft.tax,
    fxRate: draft.fxRate,
    subtype: subtype && subtype.toUpperCase() !== activityType ? subtype : undefined,
    exchangeMic: draft.exchangeMic,
    quoteCcy: draft.quoteCcy,
    instrumentType: draft.instrumentType,
    quoteMode: draft.quoteMode as ActivityImport["quoteMode"],
    providerId: draft.providerId,
    providerSymbol: draft.providerSymbol,
    errors: draft.errors,
    isValid:
      draft.status === "valid" ||
      draft.status === "warning" ||
      (draft.status === "duplicate" && !!draft.forceImport),
    lineNumber: draft.rowIndex + 1,
    isDraft: false,
    comment: draft.comment,
    description: draft.description,
    payee: draft.payee,
    forceImport: draft.forceImport ?? false,
    isExternal: isTransfer || isCredit ? draft.isExternal : undefined,
  };
}
