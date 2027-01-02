import { parseDateTimeInTimezone } from "@wealthfolio/ui";
import i18n from "i18next";
import { getActivityCurrencyPatch } from "../../activity-currency";
import {
  isAssetBackedIncomeSubtype,
  isAssetIdentityRequired,
  isCashActivity,
  isCashTransfer,
  isSecuritiesTransfer,
} from "@/lib/activity-utils";
import { buildAssetResolutionInput, normalizeOptionalString } from "@/lib/asset-resolution-input";
import { ActivityStatus, ActivityType, SUBTYPES_BY_ACTIVITY_TYPE } from "@/lib/constants";
import { isRelinkDuplicateActivity } from "@/features/wealthfolio-connect/lib/relink-duplicate";
import { chargeLinesForCopy } from "@/lib/activity-charges";
import type { Account } from "@/lib/types";
import { currentMinute, normalizeDecimalString } from "@/lib/utils";
import type {
  ActivityCreatePayload,
  ActivityUpdatePayload,
  CurrencyResolutionOptions,
  LocalTransaction,
  SavePayloadResult,
  TransactionUpdateParams,
} from "./types";
import { generateTempActivityId } from "./use-activity-grid-state";
import { isSameAccountCashFxConversion } from "../transfer-link-utils";
import { calculateIncomeFinalAmount, calculateTradeFinalAmount } from "@/lib/activity-final-amount";

export function isPairedInternalCashTransfer(transaction: LocalTransaction): boolean {
  return Boolean(
    !transaction.isNew &&
    transaction.sourceGroupId &&
    transaction.counterpartActivityId &&
    transaction.counterpartAccountId &&
    transaction.isExternal !== true &&
    (transaction.activityType === ActivityType.TRANSFER_IN ||
      transaction.activityType === ActivityType.TRANSFER_OUT) &&
    !isSecuritiesTransfer(transaction.activityType, transaction.assetSymbol, transaction.assetId),
  );
}

export function requiresTransferPairEditor(previous: LocalTransaction, next: LocalTransaction) {
  return (
    isPairedInternalCashTransfer(previous) &&
    (previous.accountId !== next.accountId || previous.currency !== next.currency)
  );
}

/**
 * Set of numeric field names for value comparison
 */
const NUMERIC_FIELDS = new Set(["quantity", "unitPrice", "amount", "fee", "tax", "fxRate"]);
// The calculation's inputs, plus what decides its rounding: the currency, and
// the account, which can change the currency.
const FINAL_AMOUNT_INPUT_FIELDS = new Set([
  "activityType",
  "subtype",
  "quantity",
  "unitPrice",
  "fee",
  "tax",
  "instrumentType",
  "currency",
  "accountId",
]);
const FINAL_CASH_ACTIVITY_TYPES = new Set<string>([
  ActivityType.BUY,
  ActivityType.SELL,
  ActivityType.DEPOSIT,
  ActivityType.WITHDRAWAL,
  ActivityType.DIVIDEND,
  ActivityType.INTEREST,
  ActivityType.CREDIT,
  ActivityType.FEE,
  ActivityType.TAX,
  ActivityType.TRANSFER_IN,
  ActivityType.TRANSFER_OUT,
]);

const isTransferActivity = (activityType: string | undefined): boolean => {
  return activityType === ActivityType.TRANSFER_IN || activityType === ActivityType.TRANSFER_OUT;
};

const isSubtypeAllowedForActivityType = (
  activityType: string | undefined,
  subtype: string | null | undefined,
): boolean => {
  if (!subtype) {
    return true;
  }
  return (SUBTYPES_BY_ACTIVITY_TYPE[activityType ?? ""] ?? []).includes(subtype);
};

const isAlwaysCashActivity = (
  activityType: string | undefined,
  subtype?: string | null,
): boolean => {
  if (!activityType) {
    return false;
  }
  return (
    isCashActivity(activityType) &&
    !isTransferActivity(activityType) &&
    !isAssetBackedIncomeSubtype(activityType, subtype)
  );
};

/**
 * Returns whether a review row has the authoritative cash amount required to
 * approve it. Security transfers are exempt because only their fee moves cash.
 */
export function hasFinalCashAmountForApproval(
  transaction: Pick<LocalTransaction, "activityType"> &
    Partial<Pick<LocalTransaction, "amount" | "assetId" | "assetSymbol" | "_amountEdited">>,
): boolean {
  if (
    !FINAL_CASH_ACTIVITY_TYPES.has(transaction.activityType) ||
    isSecuritiesTransfer(transaction.activityType, transaction.assetSymbol, transaction.assetId)
  ) {
    return true;
  }
  const amount = normalizeDecimalString(transaction.amount);
  if (amount === null) {
    return false;
  }
  const isTrade =
    transaction.activityType === ActivityType.BUY || transaction.activityType === ActivityType.SELL;
  return !isTrade || Number(amount) !== 0 || transaction._amountEdited === true;
}

export function partitionReviewRowsForApproval(transactions: LocalTransaction[]): {
  approvable: LocalTransaction[];
  incomplete: LocalTransaction[];
  relinkDuplicates: LocalTransaction[];
} {
  return transactions.reduce<{
    approvable: LocalTransaction[];
    incomplete: LocalTransaction[];
    relinkDuplicates: LocalTransaction[];
  }>(
    (partition, transaction) => {
      if (isRelinkDuplicateActivity(transaction)) {
        partition.relinkDuplicates.push(transaction);
      } else if (hasFinalCashAmountForApproval(transaction)) {
        partition.approvable.push(transaction);
      } else {
        partition.incomplete.push(transaction);
      }
      return partition;
    },
    { approvable: [], incomplete: [], relinkDuplicates: [] },
  );
}

/**
 * Converts a value to a string for API payloads.
 * Returns null for explicit null (clear), undefined for missing/invalid values.
 */
function toDecimalString(value: unknown): string | null | undefined {
  if (value === null) return null;
  if (value === undefined) return undefined;
  if (typeof value === "string" && value.trim() === "") return null;
  const normalized = normalizeDecimalString(value);
  return normalized ?? undefined;
}

/**
 * Converts a value to a timestamp for date comparison
 */
function toTimestamp(value: unknown): number | null {
  if (value instanceof Date) return value.getTime();
  if (typeof value === "string" || typeof value === "number") {
    const date = new Date(value);
    return Number.isNaN(date.getTime()) ? null : date.getTime();
  }
  return null;
}

/**
 * Compares two values for equality, handling numeric and date comparisons specially
 */
export function valuesAreEqual(field: string, prevValue: unknown, nextValue: unknown): boolean {
  if (NUMERIC_FIELDS.has(field)) {
    const normalizeForCompare = (value: unknown): string | null => {
      if (value == null) return null;
      if (typeof value === "string" && value.trim() === "") return null;
      return normalizeDecimalString(value);
    };
    return normalizeForCompare(prevValue) === normalizeForCompare(nextValue);
  }
  // Handle date field comparison by timestamp
  if (field === "date") {
    const prevTime = toTimestamp(prevValue);
    const nextTime = toTimestamp(nextValue);
    if (prevTime === null && nextTime === null) return true;
    if (prevTime === null || nextTime === null) return false;
    return prevTime === nextTime;
  }
  // The cell shows and saves a missing description as "", which would clear it.
  if (field === "description") return (prevValue ?? "") === (nextValue ?? "");
  return Object.is(prevValue, nextValue);
}

/**
 * Resolves the asset ID for a transaction.
 * For cash activities, returns undefined - backend will generate CASH:{currency}.
 * For market activities, returns the existing assetId if present.
 *
 * NOTE: This function no longer generates CASH:{currency} IDs.
 * The backend is now the sole generator of canonical asset IDs.
 */
export function resolveAssetIdForTransaction(
  transaction: LocalTransaction,
  _fallbackCurrency: string,
): string | undefined {
  // For cash activities, don't return an assetId - backend will generate CASH:{currency}
  if (isAlwaysCashActivity(transaction.activityType, transaction.subtype)) {
    return undefined;
  }

  // For market activities, return the existing assetId if present
  const existingAssetId = transaction.assetId?.trim() || transaction.assetSymbol?.trim();
  if (existingAssetId) {
    return existingAssetId;
  }

  return undefined;
}

/**
 * Creates a new draft transaction with default values.
 * Note: needsReview is set to false because needsReview=true is reserved for
 * activities created by the sync service that need user review.
 * The isNew flag is used to track locally created rows.
 */
export function createDraftTransaction(
  accounts: Account[],
  fallbackCurrency: string,
): LocalTransaction {
  const defaultAccount = accounts.find((account) => account.isActive) ?? accounts[0];
  const now = new Date().toISOString();

  return {
    id: generateTempActivityId(),
    activityType: ActivityType.BUY,
    // The date cell edits only hours and minutes, so start without seconds.
    date: currentMinute().toISOString(),
    quantity: null,
    unitPrice: null,
    amount: null,
    fee: null,
    tax: null,
    currency: defaultAccount?.currency ?? fallbackCurrency,
    needsReview: false,
    comment: "",
    createdAt: now,
    assetId: "",
    updatedAt: now,
    accountId: defaultAccount?.id ?? "",
    accountName: defaultAccount?.name ?? "",
    accountCurrency: defaultAccount?.currency ?? fallbackCurrency,
    assetSymbol: "",
    assetName: "",
    assetQuoteMode: undefined,
    subRows: undefined,
    isNew: true,
    _amountEdited: false,
  };
}

/**
 * Applies cash activity defaults for display purposes.
 * NOTE: Does NOT set assetId - backend will generate CASH:{currency} on save.
 * Just sets display-friendly values for the grid.
 * Returns a new transaction object with the defaults applied (immutable)
 */
function applyCashDefaults(
  transaction: LocalTransaction,
  resolveTransactionCurrency: TransactionUpdateParams["resolveTransactionCurrency"],
  fallbackCurrency: string,
): LocalTransaction {
  if (!isAlwaysCashActivity(transaction.activityType, transaction.subtype)) {
    return transaction;
  }
  const derivedCurrency = resolveTransactionCurrency(transaction) ?? fallbackCurrency;
  // Display "CASH" as symbol for UI clarity, but don't set assetId
  // Backend will generate the canonical CASH:{currency} ID
  return {
    ...transaction,
    assetSymbol: "CASH",
    // Clear assetId - backend generates the canonical ID
    assetId: "",
    currency: derivedCurrency.toUpperCase(),
    quantity: null,
    unitPrice: null,
  };
}

/**
 * Applies split activity defaults
 * Returns a new transaction object with the defaults applied (immutable)
 */
function applySplitDefaults(transaction: LocalTransaction): LocalTransaction {
  if (transaction.activityType !== ActivityType.SPLIT) {
    return transaction;
  }
  return {
    ...transaction,
    quantity: null,
    unitPrice: null,
  };
}

/** Whether a row's amount follows from its other fields rather than being typed. */
export function hasAutomaticAmount(
  activityType: string | undefined,
  subtype: string | null | undefined,
): boolean {
  return (
    activityType === ActivityType.BUY ||
    activityType === ActivityType.SELL ||
    isAssetBackedIncomeSubtype(activityType ?? "", subtype)
  );
}

/**
 * Fills the amount cell with a preview. The multiplier here is the row's
 * creation-time seed falling back to the instrument default - an approximation
 * of the asset's, which the grid does not have. That is why a trade preview is
 * NOT submitted (see `sendsAmount`): the backend re-derives from the asset.
 */
export function applyAutomaticFinalAmount(transaction: LocalTransaction): LocalTransaction {
  if (transaction._amountEdited) return transaction;

  let finalAmount: number | undefined;
  if (
    transaction.activityType === ActivityType.BUY ||
    transaction.activityType === ActivityType.SELL
  ) {
    finalAmount = calculateTradeFinalAmount({
      activityType: transaction.activityType,
      instrumentType: transaction.pendingInstrumentType ?? transaction.instrumentType ?? "",
      quantity: transaction.quantity,
      unitPrice: transaction.unitPrice,
      fee: transaction.fee,
      tax: transaction.tax,
      contractMultiplier: transaction.metadata?.contract_multiplier,
      currency: transaction.currency,
    });
  } else if (isAssetBackedIncomeSubtype(transaction.activityType, transaction.subtype)) {
    finalAmount = calculateIncomeFinalAmount({
      quantity: transaction.quantity,
      unitPrice: transaction.unitPrice,
      instrumentType: transaction.pendingInstrumentType ?? transaction.instrumentType,
      contractMultiplier: transaction.metadata?.contract_multiplier,
      currency: transaction.currency,
    });
  }

  if (finalAmount === undefined) return transaction;
  return { ...transaction, amount: normalizeDecimalString(finalAmount) ?? null };
}

/**
 * Applies an update to a transaction field with proper type handling and side effects
 */
export function applyTransactionUpdate(params: TransactionUpdateParams): LocalTransaction {
  const {
    transaction,
    field,
    value,
    accountLookup,
    assetCurrencyLookup,
    fallbackCurrency,
    resolveTransactionCurrency,
    timezone,
  } = params;

  let updated: LocalTransaction = { ...transaction };
  const normalizedDecimalOrNull = (value: unknown): string | null => {
    if (value == null || value === "") return null;
    return normalizeDecimalString(value) ?? null;
  };

  if (field === "date") {
    if (typeof value === "string") {
      const date = parseDateTimeInTimezone(value, timezone);
      if (date) updated = { ...updated, date: date.toISOString() };
    } else if (value instanceof Date) {
      updated = { ...updated, date: value.toISOString() };
    }
  } else if (field === "quantity") {
    const newQty = normalizedDecimalOrNull(value);
    updated = { ...updated, quantity: newQty };
    updated = applySplitDefaults(updated);
  } else if (field === "unitPrice") {
    const newUnitPrice = normalizedDecimalOrNull(value);
    updated = { ...updated, unitPrice: newUnitPrice };
    updated = applySplitDefaults(updated);
  } else if (field === "amount") {
    if (value == null || value === "") {
      updated = { ...updated, amount: null, _amountEdited: true };
    } else {
      updated = {
        ...updated,
        amount: normalizeDecimalString(value) ?? null,
        _amountEdited: true,
      };
    }
  } else if (field === "fee") {
    updated = { ...updated, fee: normalizedDecimalOrNull(value) };
  } else if (field === "tax") {
    updated = { ...updated, tax: normalizedDecimalOrNull(value) };
  } else if (field === "assetSymbol") {
    const upper = (typeof value === "string" ? value : "").trim().toUpperCase();
    // Only update assetSymbol, NOT assetId
    // For new activities, backend generates canonical assetId from symbol + exchangeMic
    // For existing activities, assetId is preserved from the original data
    updated = { ...updated, assetSymbol: upper };

    // A new symbol (pasted, filled or cleared) is another asset than the one picked,
    // so drop the pick's name, kind, quote currency and provider, and the quote mode:
    // a manual mode lets the server create the symbol without a quote currency. The
    // exchange stays, for matching an asset held there. A search pick sets these
    // again right after (handleSymbolSelect).
    if (upper !== (transaction.assetSymbol ?? "").trim().toUpperCase()) {
      updated = {
        ...updated,
        assetQuoteMode: undefined,
        pendingAssetName: undefined,
        pendingAssetKind: undefined,
        pendingQuoteCcy: undefined,
        pendingProviderId: undefined,
        pendingProviderSymbol: undefined,
      };
      // Drop the picked id, and an instrument type the user did not set: one
      // from a pick or from the saved asset belongs to the old symbol, and a
      // crypto or FX type lets the server create the new one without a quote
      // currency. A saved row still sends its stored id, which the server keeps
      // only while the symbol names that asset.
      updated = { ...updated, pendingAssetId: undefined };
      if (!hasUserInstrumentType(transaction)) {
        updated = {
          ...updated,
          instrumentType: undefined,
          pendingInstrumentType: undefined,
          _instrumentTypeFromPick: undefined,
        };
      }
    }

    // Auto-fill currency only if not already set (e.g., by handleSymbolSelect
    // which sets the correct currency from search result / quote resolution).
    // This avoids overriding minor currencies like GBp with the account's GBP.
    if (!updated.currency) {
      if (updated.accountCurrency) {
        updated = { ...updated, currency: updated.accountCurrency };
      } else {
        const assetKey = upper;
        const assetCurrency = assetCurrencyLookup.get(assetKey);
        if (assetCurrency) {
          updated = { ...updated, currency: assetCurrency };
        } else {
          updated = { ...updated, currency: fallbackCurrency };
        }
      }
    }
  } else if (field === "activityType") {
    const nextActivityType = value as ActivityType;
    const wasAssetBacked = isAssetBackedIncomeSubtype(updated.activityType, updated.subtype);
    const nextSubtype = isSubtypeAllowedForActivityType(nextActivityType, updated.subtype)
      ? updated.subtype
      : undefined;
    const nextHasAutomaticAmount = hasAutomaticAmount(nextActivityType, nextSubtype);

    updated = {
      ...updated,
      activityType: nextActivityType,
      subtype: nextSubtype,
      amount: nextHasAutomaticAmount ? null : updated.amount,
      _amountEdited: !nextHasAutomaticAmount,
    };
    if (wasAssetBacked && !isAssetBackedIncomeSubtype(nextActivityType, nextSubtype)) {
      updated = { ...updated, quantity: null, unitPrice: null };
    }
    updated = applyCashDefaults(updated, resolveTransactionCurrency, fallbackCurrency);
    updated = applySplitDefaults(updated);
  } else if (field === "accountId") {
    const newAccountId = typeof value === "string" ? value : "";
    updated = { ...updated, accountId: newAccountId };
    const account = accountLookup.get(newAccountId);
    if (account) {
      updated = {
        ...updated,
        ...getActivityCurrencyPatch({
          currency: updated.currency,
          previousCurrency: updated.currency,
          accountCurrency: account.currency,
          previousAccountCurrency: updated.accountCurrency,
          useAccountDefault: Boolean(updated.isNew || !updated.currency),
        }),
        accountName: account.name,
        accountCurrency: account.currency,
      };
    }
    updated = applyCashDefaults(updated, resolveTransactionCurrency, fallbackCurrency);
    updated = applySplitDefaults(updated);
  } else if (field === "currency") {
    const currency = typeof value === "string" ? value : updated.currency;
    updated = {
      ...updated,
      currency,
      ...getActivityCurrencyPatch({
        currency,
        previousCurrency: updated.currency,
        accountCurrency: updated.accountCurrency,
        previousAccountCurrency: updated.accountCurrency,
        useAccountDefault: false,
      }),
    };
    updated = applyCashDefaults(updated, resolveTransactionCurrency, fallbackCurrency);
    updated = applySplitDefaults(updated);
  } else if (field === "comment") {
    updated = { ...updated, comment: typeof value === "string" ? value : "" };
  } else if (field === "description") {
    updated = { ...updated, description: typeof value === "string" ? value : "" };
  } else if (field === "fxRate") {
    updated = { ...updated, fxRate: normalizeDecimalString(value) };
  } else if (field === "subtype") {
    const wasAssetBacked = isAssetBackedIncomeSubtype(updated.activityType, updated.subtype);
    const newSubtype = typeof value === "string" && value ? value : undefined;
    const isAssetBacked = isAssetBackedIncomeSubtype(updated.activityType, newSubtype);
    updated = { ...updated, subtype: newSubtype };
    if (wasAssetBacked !== isAssetBacked) {
      updated = {
        ...updated,
        amount: isAssetBacked ? null : updated.amount,
        _amountEdited: !isAssetBacked,
      };
    }
    if (isAssetBacked && updated.assetSymbol === "CASH") {
      updated = { ...updated, assetSymbol: "", assetId: "" };
    }
    if (wasAssetBacked && !isAssetBackedIncomeSubtype(updated.activityType, newSubtype)) {
      updated = { ...updated, quantity: null, unitPrice: null };
    }
    updated = applyCashDefaults(updated, resolveTransactionCurrency, fallbackCurrency);
  } else if (field === "isExternal") {
    // Explicit performance boundary stored in metadata.flow.is_external.
    updated = { ...updated, isExternal: Boolean(value) };
  } else if (field === "instrumentType") {
    // Instrument type (EQUITY, OPTION, BOND, etc.) — also set pendingInstrumentType for save payload
    const instrumentType = typeof value === "string" && value ? value : undefined;
    updated = {
      ...updated,
      instrumentType,
      pendingInstrumentType: instrumentType,
      _instrumentTypeFromPick: undefined,
    };
  }

  if (FINAL_AMOUNT_INPUT_FIELDS.has(field)) {
    updated = applyAutomaticFinalAmount(updated);
  }
  return { ...updated, updatedAt: new Date().toISOString() };
}

/**
 * Creates a currency resolution function for a given context.
 * Resolution order:
 * 1. Asset currency (from assetCurrencyLookup or cash asset ID format)
 * 2. Account currency (from transaction.accountCurrency)
 * 3. App base currency (fallbackCurrency)
 */
export function createCurrencyResolver(
  assetCurrencyLookup: Map<string, string>,
  fallbackCurrency: string,
) {
  return (
    transaction: LocalTransaction,
    options: CurrencyResolutionOptions = { includeFallback: true },
  ): string | undefined => {
    // If currency is already set on the transaction, use it
    if (transaction.currency) {
      return transaction.currency;
    }

    // 1. Try to get currency from the asset
    const assetKey = (transaction.assetId ?? transaction.assetSymbol ?? "").trim().toUpperCase();

    let cashCurrency: string | undefined;
    if (assetKey.startsWith("CASH:")) {
      const currency = assetKey.slice("CASH:".length);
      if (/^[A-Z]{3}$/.test(currency)) {
        cashCurrency = currency;
      }
    }
    const assetCurrency = cashCurrency ?? assetCurrencyLookup.get(assetKey);

    if (assetCurrency) {
      return assetCurrency;
    }

    if (options.includeFallback !== false) {
      // 2. Fall back to account currency
      if (transaction.accountCurrency) {
        return transaction.accountCurrency;
      }
      // 3. Fall back to app base currency
      return fallbackCurrency;
    }

    return undefined;
  };
}

/**
 * Builds the save payload from dirty and deleted transactions.
 *
 * Asset identification strategy:
 * - For NEW activities: send asset identity, plus an existing id when selected from search
 * - For EDITING existing: send id-only unless natural identity changed
 * - For CASH activities: don't send asset, backend generates CASH:{currency}
 */
export function buildSavePayload(
  localTransactions: LocalTransaction[],
  dirtyTransactionIds: Set<string>,
  pendingDeleteIds: Set<string>,
  resolveTransactionCurrency: (
    transaction: LocalTransaction,
    options?: CurrencyResolutionOptions,
  ) => string | undefined,
  dirtyCurrencyLookup: Map<string, string>,
  _assetCurrencyLookup: Map<string, string>,
  fallbackCurrency: string,
): SavePayloadResult {
  const creates: ActivityCreatePayload[] = [];
  const updates: ActivityUpdatePayload[] = [];
  const deleteIds = Array.from(pendingDeleteIds);

  const dirtyTransactions = localTransactions.filter((transaction) =>
    dirtyTransactionIds.has(transaction.id),
  );

  for (const transaction of dirtyTransactions) {
    const resolvedCurrency =
      resolveTransactionCurrency(transaction, { includeFallback: false }) ??
      dirtyCurrencyLookup.get(transaction.id);
    const currencyFallback = transaction.accountCurrency ?? fallbackCurrency;
    const isTransfer =
      transaction.activityType === ActivityType.TRANSFER_IN ||
      transaction.activityType === ActivityType.TRANSFER_OUT;
    const supportsBoundary = isTransfer || transaction.activityType === ActivityType.CREDIT;
    const assetSymbol = (transaction.assetSymbol || "").trim();
    const isSymbolBackedAdjustment =
      transaction.activityType === ActivityType.ADJUSTMENT && Boolean(assetSymbol);
    const isCash = isTransfer
      ? isCashTransfer(transaction.activityType, assetSymbol) || !assetSymbol
      : transaction.activityType === ActivityType.ADJUSTMENT
        ? !isSymbolBackedAdjustment
        : isAlwaysCashActivity(transaction.activityType, transaction.subtype);
    // For assets not in our lookup (new assets), send undefined currency to let the backend
    // derive it from the asset and properly register the FX pair if needed.
    // Only use account currency fallback for cash activities where the currency is deterministic.
    const currencyForPayload = resolvedCurrency ?? (isCash ? currencyFallback : undefined);

    const isNew = transaction.isNew === true;

    // Build metadata JSON if an explicit performance boundary is present.
    let metadata: Record<string, unknown> | undefined;
    if (supportsBoundary && transaction.isExternal != null) {
      // Existing updates retain metadata. New manual duplicates carry only the boundary marker
      // and the fee and tax lines below.
      const existingMeta =
        !isNew && typeof transaction.metadata === "object" ? transaction.metadata : {};
      metadata = {
        ...existingMeta,
        flow: {
          ...(existingMeta?.flow as Record<string, unknown> | undefined),
          is_external: transaction.isExternal,
        },
      };
    }
    // A new duplicate keeps its source's lines while they still add up to the row's totals.
    const chargeLines = isNew ? chargeLinesForCopy(transaction) : undefined;
    if (chargeLines) metadata = { ...metadata, ...chargeLines };
    const metadataJson = metadata ? JSON.stringify(metadata) : undefined;

    // Common payload fields (shared between create and update)
    const fxRate =
      transaction.fxRate === undefined ? undefined : toDecimalString(transaction.fxRate);
    const basePayload = {
      id: transaction.id,
      accountId: transaction.accountId,
      activityType: transaction.activityType,
      activityDate: transaction.date,
      // Activity data
      subtype: transaction.subtype ?? undefined,
      quantity: toDecimalString(transaction.quantity),
      unitPrice: toDecimalString(transaction.unitPrice),
      amount: toDecimalString(transaction.amount),
      currency: currencyForPayload,
      fee: toDecimalString(transaction.fee),
      tax: toDecimalString(transaction.tax),
      status: transaction.status,
      fxRate,
      notes: transaction.comment?.trim() || undefined,
      // Kept as typed. Left out when the row has none; "" clears it.
      description: transaction.description ?? undefined,
      metadata: metadataJson,
    };

    // Clear quantity/unitPrice for split activities (they use splitRatio in amount instead)
    if (basePayload.activityType === ActivityType.SPLIT) {
      basePayload.quantity = undefined;
      basePayload.unitPrice = undefined;
    }

    // The amount travels only when the user typed it - the backend derives
    // trade totals from the resolved asset, and a client-computed preview
    // (possibly priced with an unresolved multiplier) must not be persisted.
    // Asset-backed income composites are the exception: their amount tracks
    // quantity x price client-side (as in the dividend/interest forms)
    // because the backend only derives composite amounts that are missing.
    const sendsAmount =
      transaction._amountEdited ||
      isAssetBackedIncomeSubtype(transaction.activityType, transaction.subtype);

    // A trade total the user typed into the grid is already confirmed;
    // attest so the backend's confidence check does not queue it for review.
    // Drafts stay in their queue until explicitly approved and posted.
    const attestsCustomTotal =
      transaction._amountEdited === true &&
      (transaction.activityType === ActivityType.BUY ||
        transaction.activityType === ActivityType.SELL) &&
      transaction.status !== ActivityStatus.DRAFT;

    if (isNew) {
      const createPayload: ActivityCreatePayload = {
        sourceGroupId: transaction.sourceGroupId,
        ...basePayload,
        amount: sendsAmount ? basePayload.amount : undefined,
        ...(attestsCustomTotal && { needsReview: false }),
      };
      const idempotencyKey = normalizeOptionalString(transaction.idempotencyKey);
      if (idempotencyKey) {
        createPayload.idempotencyKey = idempotencyKey;
      }

      if (!isCash) {
        // For NEW market activities: send asset identity for backend resolution.
        const symbol = (transaction.assetSymbol || "").trim().toUpperCase();
        if (symbol) {
          createPayload.asset = buildAssetResolutionInput({
            id: transaction.pendingAssetId,
            symbol,
            exchangeMic: normalizeOptionalString(transaction.exchangeMic),
            kind: normalizeOptionalString(transaction.pendingAssetKind),
            name: normalizeOptionalString(transaction.pendingAssetName),
            quoteMode: normalizeOptionalString(transaction.assetQuoteMode),
            quoteCcy: normalizeOptionalString(transaction.pendingQuoteCcy),
            instrumentType: normalizeOptionalString(transaction.pendingInstrumentType),
            providerId: transaction.pendingProviderId,
            providerSymbol: transaction.pendingProviderSymbol,
          });
        }
      }
      // For cash activities: don't send asset - backend generates CASH:{currency}

      creates.push(createPayload);
    } else {
      // needsReview travels only when it changed - sending false on every save
      // would read as a standing approval and mute the confidence check. A
      // total the user typed this session is the exception: that edit is its
      // own review, so it attests explicitly.
      const updatePayload: ActivityUpdatePayload = {
        ...basePayload,
        notes: basePayload.notes ?? null,
        amount: sendsAmount ? basePayload.amount : undefined,
        subtype: transaction.subtype ?? "",
        needsReview: attestsCustomTotal
          ? false
          : transaction.needsReview === transaction._originalNeedsReview
            ? undefined
            : transaction.needsReview,
      };

      if (isCash && transaction._originalAssetId) {
        updatePayload.asset = {};
      }

      if (!isCash) {
        const currentSymbol = (transaction.assetSymbol || "").trim().toUpperCase();
        const originalSymbol = (transaction._originalAssetSymbol || "").trim().toUpperCase();
        const currentExchangeMic = (
          normalizeOptionalString(transaction.exchangeMic) ?? ""
        ).toUpperCase();
        const originalExchangeMic = (
          normalizeOptionalString(transaction._originalExchangeMic) ?? ""
        ).toUpperCase();
        const currentInstrumentType = (
          normalizeOptionalString(transaction.instrumentType) ??
          normalizeOptionalString(transaction.pendingInstrumentType) ??
          ""
        ).toUpperCase();
        const originalInstrumentType = (
          normalizeOptionalString(transaction._originalInstrumentType) ?? ""
        ).toUpperCase();
        const symbolChanged = currentSymbol !== originalSymbol;
        const exchangeChanged = currentExchangeMic !== originalExchangeMic;
        const instrumentTypeChanged = currentInstrumentType !== originalInstrumentType;
        const hasPendingQuoteCcy = !!normalizeOptionalString(transaction.pendingQuoteCcy);
        const hasPendingProviderRef =
          !!transaction.pendingProviderId || !!transaction.pendingProviderSymbol;
        const identityChanged =
          symbolChanged ||
          exchangeChanged ||
          instrumentTypeChanged ||
          hasPendingQuoteCcy ||
          hasPendingProviderRef;

        if (identityChanged && currentSymbol) {
          // Asset identity changed: send id + natural identity for backend verification/re-resolution.
          updatePayload.asset = buildAssetResolutionInput({
            id: transaction.pendingAssetId ?? transaction._originalAssetId,
            symbol: currentSymbol,
            exchangeMic: normalizeOptionalString(transaction.exchangeMic),
            kind: normalizeOptionalString(transaction.pendingAssetKind),
            name: normalizeOptionalString(transaction.pendingAssetName),
            quoteMode: normalizeOptionalString(transaction.assetQuoteMode),
            quoteCcy: normalizeOptionalString(transaction.pendingQuoteCcy),
            instrumentType:
              normalizeOptionalString(transaction.pendingInstrumentType) ??
              normalizeOptionalString(transaction.instrumentType),
            providerId: transaction.pendingProviderId,
            providerSymbol: transaction.pendingProviderSymbol,
          });
        } else if (transaction._originalAssetId) {
          // Asset identity unchanged: send id-only.
          updatePayload.asset = buildAssetResolutionInput({ id: transaction._originalAssetId });
        }
      }

      updates.push(updatePayload);
    }
  }

  return {
    creates,
    updates,
    deleteIds,
  };
}

/** Whether the row's instrument type was set in the Instrument column, not by a pick or the saved asset. */
export function hasUserInstrumentType(transaction: LocalTransaction): boolean {
  return !!transaction.pendingInstrumentType && !transaction._instrumentTypeFromPick;
}

/**
 * Fields that are tracked for changes in the data grid
 */
export const TRACKED_FIELDS: (keyof LocalTransaction)[] = [
  "activityType",
  "subtype",
  "isExternal",
  "instrumentType",
  "date",
  "assetSymbol",
  "quantity",
  "unitPrice",
  "amount",
  "fee",
  "tax",
  "fxRate",
  "accountId",
  "currency",
  "description",
  "comment",
];

/**
 * Column IDs that should be pinned to the left/right of the grid
 */
export const PINNED_COLUMNS = {
  left: ["select", "date", "accountName", "activityType"] as const,
  right: ["actions"] as const,
};

/**
 * Validation error for a transaction
 */
export interface TransactionValidationError {
  transactionId: string;
  field: string;
  message: string;
}

/**
 * Result of validating transactions before save
 */
export interface ValidationResult {
  isValid: boolean;
  errors: TransactionValidationError[];
}

/**
 * Validates a single transaction before save
 */
function validateTransaction(transaction: LocalTransaction): TransactionValidationError[] {
  const errors: TransactionValidationError[] = [];

  // Required field: accountId
  if (!transaction.accountId?.trim()) {
    errors.push({
      transactionId: transaction.id,
      field: "accountId",
      message: i18n.t("activity:validation.account_is_required"),
    });
  }

  // Required field: activityType
  if (!transaction.activityType) {
    errors.push({
      transactionId: transaction.id,
      field: "activityType",
      message: i18n.t("activity:validation.activity_type_is_required"),
    });
  }

  // Required field: date
  if (!transaction.date) {
    errors.push({
      transactionId: transaction.id,
      field: "date",
      message: i18n.t("activity:validation.date_is_required"),
    });
  }

  // Non-cash and asset-backed income activities require a symbol
  if (isAssetIdentityRequired(transaction.activityType, transaction.subtype)) {
    const hasSymbol = transaction.assetSymbol?.trim() || transaction.assetId?.trim();
    if (!hasSymbol) {
      errors.push({
        transactionId: transaction.id,
        field: "assetSymbol",
        message: i18n.t("activity:validation.symbol_is_required_for_this_activity_type"),
      });
    }
  }

  if (isAssetBackedIncomeSubtype(transaction.activityType, transaction.subtype)) {
    const quantity = transaction.quantity != null ? Number.parseFloat(transaction.quantity) : NaN;
    const unitPrice =
      transaction.unitPrice != null ? Number.parseFloat(transaction.unitPrice) : NaN;
    const amount = transaction.amount != null ? Number.parseFloat(transaction.amount) : NaN;

    if (!(quantity > 0)) {
      errors.push({
        transactionId: transaction.id,
        field: "quantity",
        message: i18n.t("activity:validation.received_quantity_is_required"),
      });
    }
    if (!(unitPrice > 0) && !(amount > 0)) {
      errors.push({
        transactionId: transaction.id,
        field: "unitPrice",
        message: i18n.t("activity:validation.either_income_amount_or_fmv_per_unit_is_required"),
      });
    }
  }

  if (
    transaction._originalNeedsReview === true &&
    transaction.needsReview === false &&
    !hasFinalCashAmountForApproval(transaction)
  ) {
    errors.push({
      transactionId: transaction.id,
      field: "amount",
      message: i18n.t("activity:validation.final_cash"),
    });
  }

  // Validate non-negative values for certain fields
  if (transaction.fee != null && parseFloat(transaction.fee) < 0) {
    errors.push({
      transactionId: transaction.id,
      field: "fee",
      message: i18n.t("activity:validation.fee_cannot_be_negative"),
    });
  }

  if (transaction.tax != null && parseFloat(transaction.tax) < 0) {
    errors.push({
      transactionId: transaction.id,
      field: "tax",
      message: i18n.t("activity:validation.tax_cannot_be_negative"),
    });
  }

  if (transaction.fxRate != null && parseFloat(transaction.fxRate) < 0) {
    errors.push({
      transactionId: transaction.id,
      field: "fxRate",
      message: i18n.t("activity:validation.fx_non_negative"),
    });
  }

  return errors;
}

/**
 * A duplicated transfer pair is two new rows sharing a group: deleting either
 * deletes both, as deleting one leg of a saved pair does.
 */
export function withNewPairPartners(
  rows: LocalTransaction[],
  localTransactions: LocalTransaction[],
): LocalTransaction[] {
  const ids = new Set(rows.map((row) => row.id));
  const groups = new Set(
    rows.filter((row) => row.isNew && row.sourceGroupId).map((row) => row.sourceGroupId),
  );
  const partners = localTransactions.filter(
    (row) => row.isNew && row.sourceGroupId && groups.has(row.sourceGroupId) && !ids.has(row.id),
  );
  return [...rows, ...partners];
}

/**
 * Validates all dirty transactions before save
 */
export function validateTransactionsForSave(
  localTransactions: LocalTransaction[],
  dirtyTransactionIds: Set<string>,
): ValidationResult {
  const errors: TransactionValidationError[] = [];

  const dirtyTransactions = localTransactions.filter((transaction) =>
    dirtyTransactionIds.has(transaction.id),
  );

  for (const transaction of dirtyTransactions) {
    const transactionErrors = validateTransaction(transaction);
    errors.push(...transactionErrors);
  }

  // A duplicated transfer pair is saved as two new rows sharing a group. Edits
  // or a partial delete must not store an orphan leg, or a same-account pair
  // in one currency.
  const newGroups = new Map<string, LocalTransaction[]>();
  for (const transaction of dirtyTransactions) {
    if (!transaction.isNew || !transaction.sourceGroupId) continue;
    newGroups.set(transaction.sourceGroupId, [
      ...(newGroups.get(transaction.sourceGroupId) ?? []),
      transaction,
    ]);
  }
  for (const legs of newGroups.values()) {
    const [first, second] = legs;
    const isPair =
      legs.length === 2 &&
      [first.activityType, second.activityType].sort().join() ===
        [ActivityType.TRANSFER_IN, ActivityType.TRANSFER_OUT].join() &&
      (first.accountId !== second.accountId || isSameAccountCashFxConversion(first, second));
    if (!isPair) {
      for (const leg of legs) {
        errors.push({
          transactionId: leg.id,
          field: "activityType",
          message: i18n.t("activity:validation.transfer_pair"),
        });
      }
    }
  }

  return {
    isValid: errors.length === 0,
    errors,
  };
}
