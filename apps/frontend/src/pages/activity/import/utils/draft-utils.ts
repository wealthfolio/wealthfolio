import englishActivity from "@/i18n/locales/en/activity.json";
import type { LocalDraftErrorMessages } from "./draft-validation-messages";
import { ACTIVITY_SUBTYPES, AccountType, ActivityType, ImportFormat } from "@/lib/constants";
import { canonicalizeActivitySubtype } from "@/lib/activity-utils";
import type { ActivityImport } from "@/lib/types";
// By subpath: the date-fns index loads every function, and many tests reach this file.
import { isValid } from "date-fns/isValid";
import { parseISO } from "date-fns/parseISO";
import { hasPositiveValue, hasNonZeroValue } from "./review-draft-utils";
import type { DraftActivity, DraftActivityStatus } from "../context";
import { getAllowedActivityTypesForAccountType } from "./activity-import-profile";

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

/**
 * The fields that can read each CSV header, in `fields` order: every header a field lists,
 * fallback headers included, since any of them can supply its value.
 */
export function getHeaderFields(
  fieldMappings: Record<string, string | string[]>,
  fields: readonly ImportFormat[],
): Map<string, ImportFormat[]> {
  const headerFields = new Map<string, ImportFormat[]>();
  for (const field of fields) {
    const value = fieldMappings[field];
    if (!value) continue;
    for (const header of new Set(Array.isArray(value) ? value : [value])) {
      headerFields.set(header, [...(headerFields.get(header) ?? []), field]);
    }
  }
  return headerFields;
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

export function hasExpenseReversalInference(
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

const REIMBURSEMENT_LABELS = new Set([
  "REIMBURSEMENT",
  "REIMBURSED",
  "REIMBURSE",
  "EXPENSEREIMBURSEMENT",
]);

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
  const localKeys = new Map<string, { key: string; params?: Record<string, string> }>();
  const localMessage = (
    key: `activity:validation.${keyof typeof englishActivity.validation}`,
    params?: Record<string, string>,
  ): string => {
    const name = key.slice(
      "activity:validation.".length,
    ) as keyof typeof englishActivity.validation;
    const message = englishActivity.validation[name].replace(
      /\{\{(\w+)\}\}/g,
      (_, param: string) => params?.[param] ?? "",
    );
    localKeys.set(message, { key, params });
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
    errors.activityType = [
      draft.typeInFile
        ? localMessage("activity:validation.type_in_file_not_imported", {
            type: draft.typeInFile,
          })
        : localMessage("activity:validation.activity_type_is_required"),
    ];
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

  if (draft.correctionOf) {
    errors.general = [localMessage("activity:validation.statement_correction")];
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
        ...localKeys.get(originalMessage)!,
        originalMessage,
      })),
    ]),
  );
  return { status, errors, warnings, localErrorMessages };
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
    sourceRecordId: draft.sourceRecordId,
  };
}
