import { getTransferRate } from "../hooks/use-internal-transfer-currencies";
import type { ComponentType } from "react";
import {
  ACTIVITY_SUBTYPES,
  ActivityType,
  InstrumentType,
  METADATA_CONTRACT_MULTIPLIER,
  QuoteMode,
} from "@/lib/constants";
import { editableNote, isCashSymbol, isSecuritiesTransfer } from "@/lib/activity-utils";
import { chargeLineDefaults, chargeLinesMetadata } from "@/lib/activity-charges";
import { parseOccSymbol } from "@/lib/occ-symbol";
import type { ActivityDetails } from "@/lib/types";
import { currentMinute } from "@/lib/utils";
import { BuyForm, type BuyFormValues } from "../components/forms/buy-form";
import { SellForm, type SellFormValues } from "../components/forms/sell-form";
import { DepositForm, type DepositFormValues } from "../components/forms/deposit-form";
import { WithdrawalForm, type WithdrawalFormValues } from "../components/forms/withdrawal-form";
import { DividendForm, type DividendFormValues } from "../components/forms/dividend-form";
import { TransferForm, type TransferFormValues } from "../components/forms/transfer-form";
import { ConversionForm, type ConversionFormValues } from "../components/forms/conversion-form";
import { SplitForm, type SplitFormValues } from "../components/forms/split-form";
import { FeeForm, type FeeFormValues } from "../components/forms/fee-form";
import { InterestForm, type InterestFormValues } from "../components/forms/interest-form";
import { TaxForm, type TaxFormValues } from "../components/forms/tax-form";
import { CreditForm, type CreditFormValues } from "../components/forms/credit-form";
import { AdjustmentForm, type AdjustmentFormValues } from "../components/forms/adjustment-form";
import type { AccountSelectOption } from "../components/forms/fields";
import type { NewActivityFormValues } from "../components/forms/schemas";
import { conversionFirstDate, isLeavingConversionRow } from "../utils/conversion-counterpart";

// Picker activity types (TRANSFER_IN/OUT merged into TRANSFER)
export type PickerActivityType =
  | typeof ActivityType.BUY
  | typeof ActivityType.SELL
  | typeof ActivityType.DEPOSIT
  | typeof ActivityType.WITHDRAWAL
  | typeof ActivityType.DIVIDEND
  | "TRANSFER"
  | "CONVERSION"
  | typeof ActivityType.SPLIT
  | typeof ActivityType.FEE
  | typeof ActivityType.INTEREST
  | typeof ActivityType.TAX
  | typeof ActivityType.CREDIT
  | typeof ActivityType.ADJUSTMENT;

// Form values union type
export type ActivityFormValues =
  | BuyFormValues
  | SellFormValues
  | DepositFormValues
  | WithdrawalFormValues
  | DividendFormValues
  | TransferFormValues
  | ConversionFormValues
  | SplitFormValues
  | FeeFormValues
  | InterestFormValues
  | TaxFormValues
  | CreditFormValues
  | AdjustmentFormValues;

// Common form props interface
export interface ActivityFormComponentProps<T> {
  accounts: AccountSelectOption[];
  defaultValues?: Partial<T>;
  onSubmit: (data: T) => void | Promise<void>;
  onCancel?: () => void;
  isLoading?: boolean;
  isEditing?: boolean;
  originalActivity?: Partial<ActivityDetails>;
  /** Offers the cash deposit option on a buy. Defaults to new activities only. */
  allowCashDeposit?: boolean;
}

// Config for each activity type
export interface ActivityTypeConfig<TFormValues = unknown> {
  component: ComponentType<ActivityFormComponentProps<TFormValues>>;
  activityType: string; // The actual ActivityType to submit
  getDefaults: (
    activity: Partial<ActivityDetails> | undefined,
    accounts: AccountSelectOption[],
  ) => Partial<TFormValues>;
  toPayload: (data: TFormValues) => Partial<NewActivityFormValues>;
}

// Normalize a numeric value to its absolute value (direction is determined by activity type)
function absNum(value: string | number | null | undefined): number | undefined {
  if (value == null) return undefined;
  const n = typeof value === "string" ? Number(value) : value;
  return Number.isFinite(n) ? Math.abs(n) : undefined;
}

// Metadata keys a form writes, merged over the stored blob by core; no key, no patch.
function metadataPatch(...parts: (Record<string, unknown> | false | undefined)[]) {
  const metadata: Record<string, unknown> = Object.assign({}, ...parts.filter(Boolean));
  return Object.keys(metadata).length > 0 ? { metadata } : {};
}

// Base defaults shared by most forms
function getBaseDefaults(
  activity: Partial<ActivityDetails> | undefined,
  accounts: AccountSelectOption[],
) {
  return {
    accountId: activity?.accountId ?? (accounts.length === 1 ? accounts[0].value : ""),
    activityDate: activity?.date ? new Date(activity.date) : currentMinute(),
    comment: editableNote(activity?.comment, activity) ?? null,
    description: activity?.description ?? undefined,
  };
}

function selectedExistingAsset(
  assetSymbol: string | null | undefined,
  existingAssetId: string | null | undefined,
  instrumentType?: string | null,
) {
  if (!assetSymbol?.trim()) return {};
  if (instrumentType?.trim().toUpperCase() === InstrumentType.OPTION) return {};

  const id = existingAssetId?.trim();
  return id ? { existingAssetId: id } : {};
}

/**
 * The stored asset as a prefilled symbol field carries it: kept unchanged, the
 * save resolves to that asset (a bond stays a bond, also after a change of
 * type) instead of one inferred from the symbol. Picking or clearing a symbol
 * replaces all three.
 */
function storedAssetIdentity(activity: Partial<ActivityDetails> | undefined) {
  if (!activity?.assetId) return {};
  return {
    existingAssetId: activity.assetId,
    symbolInstrumentType: activity.instrumentType ?? undefined,
    symbolQuoteCcy: activity.assetQuoteCcy ?? activity.currency ?? undefined,
  };
}

function hasConcreteAdjustmentAsset(
  assetSymbol: string | null | undefined,
  assetId: string | null | undefined,
): boolean {
  const symbol = assetSymbol?.trim();
  if (symbol) {
    return symbol.toUpperCase() !== "CASH" && !isCashSymbol(symbol);
  }

  const id = assetId?.trim();
  return Boolean(id && id.toUpperCase() !== "CASH" && !isCashSymbol(id));
}

// Configuration for each activity type
export const ACTIVITY_FORM_CONFIG: Record<
  PickerActivityType,
  ActivityTypeConfig<ActivityFormValues>
> = {
  BUY: {
    component: BuyForm as ComponentType<ActivityFormComponentProps<ActivityFormValues>>,
    activityType: ActivityType.BUY,
    getDefaults: (activity, accounts) => {
      const base = {
        ...getBaseDefaults(activity, accounts),
        assetId: activity?.assetSymbol ?? activity?.assetId ?? "",
        symbolInstrumentType: activity?.instrumentType ?? undefined,
        symbolQuoteCcy: activity?.assetQuoteCcy ?? activity?.currency ?? undefined,
        quantity: absNum(activity?.quantity),
        unitPrice: absNum(activity?.unitPrice),
        amount: absNum(activity?.amount),
        fee: absNum(activity?.fee) || undefined,
        tax: absNum(activity?.tax) || undefined,
        ...chargeLineDefaults(activity, ["fee", "tax"]),
        subtype: activity?.subtype ?? null,
        quoteMode:
          activity?.assetQuoteMode === QuoteMode.MANUAL ? QuoteMode.MANUAL : QuoteMode.MARKET,
        // Advanced options
        currency: activity?.currency,
        fxRate: activity?.fxRate == null ? undefined : Number(activity.fxRate),
        exchangeMic: activity?.exchangeMic,
      };

      // Populate option-specific fields from OCC symbol when editing
      if (activity?.instrumentType === InstrumentType.OPTION) {
        const parsed = parseOccSymbol(activity.assetSymbol ?? "");
        return {
          ...base,
          assetType: "option" as const,
          assetKind: InstrumentType.OPTION,
          underlyingSymbol: parsed?.underlying ?? "",
          strikePrice: parsed?.strikePrice,
          expirationDate: parsed?.expiration,
          optionType: parsed?.optionType,
          contractMultiplier: absNum(activity?.assetContractMultiplier) ?? 100,
          subtype: activity?.subtype ?? ACTIVITY_SUBTYPES.POSITION_OPEN,
        };
      }

      // Populate bond-specific fields when editing
      if (activity?.instrumentType === InstrumentType.BOND) {
        return {
          ...base,
          assetType: "bond" as const,
          assetKind: InstrumentType.BOND,
        };
      }

      return base;
    },
    toPayload: (data) => {
      const d = data as BuyFormValues & { needsReview?: boolean; accountCurrency?: string };
      return {
        ...(d.includeCashDeposit && {
          includeCashDeposit: true,
          accountCurrency: d.accountCurrency,
        }),
        // Set by the form only when the user confirmed a custom total.
        ...(d.needsReview !== undefined && { needsReview: d.needsReview }),
        accountId: d.accountId,
        activityDate: d.activityDate,
        assetId: d.assetId,
        ...selectedExistingAsset(d.assetId, d.existingAssetId, d.symbolInstrumentType),
        quantity: d.quantity,
        unitPrice: d.unitPrice,
        amount: d.amount,
        fee: d.fee,
        tax: d.tax,
        subtype: d.subtype ?? undefined,
        comment: d.comment,
        description: d.description,
        quoteMode: d.quoteMode,
        exchangeMic: d.exchangeMic ?? undefined,
        symbolQuoteCcy: d.symbolQuoteCcy ?? undefined,
        symbolInstrumentType: d.symbolInstrumentType ?? undefined,
        assetKind: d.assetKind ?? undefined,
        currency: d.currency,
        fxRate: d.fxRate,
        assetMetadata: d.assetMetadata
          ? {
              name: d.assetMetadata.name ?? undefined,
              kind: d.assetMetadata.kind ?? undefined,
              exchangeMic: d.assetMetadata.exchangeMic ?? undefined,
              providerId: d.assetMetadata.providerId ?? undefined,
              providerSymbol: d.assetMetadata.providerSymbol ?? undefined,
            }
          : undefined,
        // Only a NON-STANDARD multiplier is sent: the asset owns the
        // multiplier, and this metadata exists solely to seed a brand-new
        // option asset at creation. Sending the default would write an
        // override the asset never asked for.
        ...metadataPatch(
          d.symbolInstrumentType === InstrumentType.OPTION &&
            d.contractMultiplier != null &&
            d.contractMultiplier !== 100 && {
              [METADATA_CONTRACT_MULTIPLIER]: d.contractMultiplier,
            },
          chargeLinesMetadata(d),
        ),
      };
    },
  },

  SELL: {
    component: SellForm as ComponentType<ActivityFormComponentProps<ActivityFormValues>>,
    activityType: ActivityType.SELL,
    getDefaults: (activity, accounts) => {
      const base = {
        ...getBaseDefaults(activity, accounts),
        assetId: activity?.assetSymbol ?? activity?.assetId ?? "",
        ...selectedExistingAsset(
          activity?.assetSymbol,
          activity?.assetId,
          activity?.instrumentType,
        ),
        symbolInstrumentType: activity?.instrumentType ?? undefined,
        symbolQuoteCcy: activity?.assetQuoteCcy ?? activity?.currency ?? undefined,
        quantity: absNum(activity?.quantity),
        unitPrice: absNum(activity?.unitPrice),
        amount: absNum(activity?.amount),
        fee: absNum(activity?.fee) || undefined,
        tax: absNum(activity?.tax) || undefined,
        ...chargeLineDefaults(activity, ["fee", "tax"]),
        subtype: activity?.subtype ?? null,
        quoteMode:
          activity?.assetQuoteMode === QuoteMode.MANUAL ? QuoteMode.MANUAL : QuoteMode.MARKET,
        // Advanced options
        currency: activity?.currency,
        fxRate: activity?.fxRate == null ? undefined : Number(activity.fxRate),
        exchangeMic: activity?.exchangeMic,
      };

      // Populate option-specific fields from OCC symbol when editing
      if (activity?.instrumentType === InstrumentType.OPTION) {
        const parsed = parseOccSymbol(activity.assetSymbol ?? "");
        return {
          ...base,
          assetType: "option" as const,
          assetKind: InstrumentType.OPTION,
          underlyingSymbol: parsed?.underlying ?? "",
          strikePrice: parsed?.strikePrice,
          expirationDate: parsed?.expiration,
          optionType: parsed?.optionType,
          contractMultiplier: absNum(activity?.assetContractMultiplier) ?? 100,
          subtype: activity?.subtype ?? ACTIVITY_SUBTYPES.POSITION_CLOSE,
        };
      }

      // Populate bond-specific fields when editing
      if (activity?.instrumentType === InstrumentType.BOND) {
        return {
          ...base,
          assetType: "bond" as const,
          assetKind: InstrumentType.BOND,
        };
      }

      return base;
    },
    toPayload: (data) => {
      const d = data as SellFormValues & { needsReview?: boolean };
      return {
        // Set by the form only when the user confirmed a custom total.
        ...(d.needsReview !== undefined && { needsReview: d.needsReview }),
        accountId: d.accountId,
        activityDate: d.activityDate,
        assetId: d.assetId,
        ...selectedExistingAsset(d.assetId, d.existingAssetId, d.symbolInstrumentType),
        quantity: d.quantity,
        unitPrice: d.unitPrice,
        amount: d.amount,
        fee: d.fee,
        tax: d.tax,
        subtype: d.subtype ?? undefined,
        comment: d.comment,
        description: d.description,
        quoteMode: d.quoteMode,
        exchangeMic: d.exchangeMic ?? undefined,
        symbolQuoteCcy: d.symbolQuoteCcy ?? undefined,
        symbolInstrumentType: d.symbolInstrumentType ?? undefined,
        assetKind: d.assetKind ?? undefined,
        currency: d.currency,
        fxRate: d.fxRate,
        assetMetadata: d.assetMetadata
          ? {
              name: d.assetMetadata.name ?? undefined,
              kind: d.assetMetadata.kind ?? undefined,
              exchangeMic: d.assetMetadata.exchangeMic ?? undefined,
              providerId: d.assetMetadata.providerId ?? undefined,
              providerSymbol: d.assetMetadata.providerSymbol ?? undefined,
            }
          : undefined,
        // Only a NON-STANDARD multiplier is sent: the asset owns the
        // multiplier, and this metadata exists solely to seed a brand-new
        // option asset at creation. Sending the default would write an
        // override the asset never asked for.
        ...metadataPatch(
          d.symbolInstrumentType === InstrumentType.OPTION &&
            d.contractMultiplier != null &&
            d.contractMultiplier !== 100 && {
              [METADATA_CONTRACT_MULTIPLIER]: d.contractMultiplier,
            },
          chargeLinesMetadata(d),
        ),
      };
    },
  },

  DEPOSIT: {
    component: DepositForm as ComponentType<ActivityFormComponentProps<ActivityFormValues>>,
    activityType: ActivityType.DEPOSIT,
    getDefaults: (activity, accounts) => ({
      ...getBaseDefaults(activity, accounts),
      amount: absNum(activity?.amount),
      // Advanced options
      currency: activity?.currency,
      fxRate: activity?.fxRate == null ? undefined : Number(activity.fxRate),
    }),
    toPayload: (data) => {
      const d = data as DepositFormValues;
      return {
        accountId: d.accountId,
        activityDate: d.activityDate,
        amount: d.amount,
        comment: d.comment,
        description: d.description,
        currency: d.currency,
        fxRate: d.fxRate,
      };
    },
  },

  WITHDRAWAL: {
    component: WithdrawalForm as ComponentType<ActivityFormComponentProps<ActivityFormValues>>,
    activityType: ActivityType.WITHDRAWAL,
    getDefaults: (activity, accounts) => ({
      ...getBaseDefaults(activity, accounts),
      amount: absNum(activity?.amount),
      // Advanced options
      currency: activity?.currency,
      fxRate: activity?.fxRate == null ? undefined : Number(activity.fxRate),
    }),
    toPayload: (data) => {
      const d = data as WithdrawalFormValues;
      return {
        accountId: d.accountId,
        activityDate: d.activityDate,
        amount: d.amount,
        comment: d.comment,
        description: d.description,
        currency: d.currency,
        fxRate: d.fxRate,
      };
    },
  },

  DIVIDEND: {
    component: DividendForm as ComponentType<ActivityFormComponentProps<ActivityFormValues>>,
    activityType: ActivityType.DIVIDEND,
    getDefaults: (activity, accounts) => ({
      ...getBaseDefaults(activity, accounts),
      symbol: activity?.assetSymbol ?? activity?.assetId ?? "",
      ...storedAssetIdentity(activity),
      amount: absNum(activity?.amount),
      tax: absNum(activity?.tax) || undefined,
      ...chargeLineDefaults(activity, ["tax"]),
      unitPrice: absNum(activity?.unitPrice),
      quantity: absNum(activity?.quantity),
      // Advanced options
      currency: activity?.currency,
      fxRate: activity?.fxRate == null ? undefined : Number(activity.fxRate),
      subtype: activity?.subtype ?? null,
      exchangeMic: activity?.exchangeMic,
    }),
    toPayload: (data) => {
      const d = data as DividendFormValues;
      const isAssetBackedDividend =
        d.subtype === ACTIVITY_SUBTYPES.DRIP || d.subtype === ACTIVITY_SUBTYPES.DIVIDEND_IN_KIND;
      return {
        accountId: d.accountId,
        activityDate: d.activityDate,
        assetId: d.symbol,
        ...selectedExistingAsset(d.symbol, d.existingAssetId, d.symbolInstrumentType),
        amount: d.amount,
        tax: d.tax,
        unitPrice: isAssetBackedDividend ? d.unitPrice : null,
        quantity: isAssetBackedDividend ? d.quantity : null,
        comment: d.comment,
        description: d.description,
        subtype: d.subtype ?? null,
        currency: d.currency,
        fxRate: d.fxRate,
        exchangeMic: d.exchangeMic ?? undefined,
        symbolQuoteCcy: d.symbolQuoteCcy ?? undefined,
        symbolInstrumentType: d.symbolInstrumentType ?? undefined,
        assetMetadata: d.assetMetadata
          ? {
              name: d.assetMetadata.name ?? undefined,
              kind: d.assetMetadata.kind ?? undefined,
              exchangeMic: d.assetMetadata.exchangeMic ?? undefined,
              providerId: d.assetMetadata.providerId ?? undefined,
              providerSymbol: d.assetMetadata.providerSymbol ?? undefined,
            }
          : undefined,
        ...metadataPatch(chargeLinesMetadata(d)),
      };
    },
  },

  TRANSFER: {
    component: TransferForm as ComponentType<ActivityFormComponentProps<ActivityFormValues>>,
    activityType: ActivityType.TRANSFER_OUT,
    getDefaults: (activity, _accounts) => {
      // Derive transferMode from existing activity data
      const transferIsSecurity = isSecuritiesTransfer(
        activity?.activityType ?? "",
        activity?.assetSymbol,
        activity?.assetId,
      );
      const transferMode = transferIsSecurity ? "securities" : "cash";
      // Reflect only the persisted external flag. Unpaired transfers stay unchecked
      // until the user explicitly marks them external.
      const flowMetadata = activity?.metadata?.flow as { is_external?: boolean } | undefined;
      const isExternal = flowMetadata?.is_external === true;
      // Derive direction from activity type
      const direction = activity?.activityType === ActivityType.TRANSFER_IN ? "in" : "out";
      const editingTransferIn = activity?.activityType === ActivityType.TRANSFER_IN;
      const sourceAmount = editingTransferIn
        ? (absNum(activity?.counterpartAmount) ?? absNum(activity?.amount))
        : absNum(activity?.amount);
      const destinationAmount = editingTransferIn
        ? absNum(activity?.amount)
        : (absNum(activity?.counterpartAmount) ?? absNum(activity?.amount));
      const sourceCurrency = editingTransferIn
        ? (activity?.counterpartCurrency ?? activity?.currency)
        : activity?.currency;
      const destinationCurrency = editingTransferIn
        ? activity?.currency
        : (activity?.counterpartCurrency ?? activity?.currency);
      return {
        isExternal,
        direction,
        accountId: isExternal ? (activity?.accountId ?? "") : "",
        fromAccountId: !isExternal
          ? editingTransferIn
            ? (activity?.counterpartAccountId ?? "")
            : (activity?.accountId ?? "")
          : "",
        toAccountId: !isExternal
          ? editingTransferIn
            ? (activity?.accountId ?? "")
            : (activity?.counterpartAccountId ?? "")
          : "",
        activityDate: activity?.date ? new Date(activity.date) : currentMinute(),
        transferMode,
        amount: absNum(activity?.amount),
        sourceAmount,
        destinationAmount,
        sourceCurrency,
        destinationCurrency,
        assetId: transferIsSecurity ? (activity?.assetSymbol ?? activity?.assetId ?? null) : null,
        // The stored asset itself, so an edit keeps it (a bond stays a bond)
        // instead of resolving a new one from the symbol.
        ...(transferIsSecurity && {
          existingAssetId: activity?.assetId ?? undefined,
          symbolInstrumentType: activity?.instrumentType ?? undefined,
          symbolQuoteCcy: activity?.assetQuoteCcy ?? activity?.currency ?? undefined,
        }),
        quantity: transferIsSecurity ? (absNum(activity?.quantity) ?? null) : null,
        unitPrice: transferIsSecurity ? (absNum(activity?.unitPrice) ?? null) : null,
        comment: editableNote(activity?.comment, activity) ?? null,
        description: activity?.description ?? undefined,
        // Advanced options
        currency: activity?.currency,
        transferRate: getTransferRate(sourceAmount, destinationAmount),
        fxRate:
          absNum(
            activity?.fxRate ??
              (transferMode === "securities" ? activity?.counterpartFxRate : undefined),
          ) ?? undefined,
        subtype: activity?.subtype ?? null,
        quoteMode:
          activity?.assetQuoteMode === QuoteMode.MANUAL ? QuoteMode.MANUAL : QuoteMode.MARKET,
        exchangeMic: activity?.exchangeMic,
      };
    },
    toPayload: (data) => {
      const d = data as TransferFormValues;
      const accountId = d.isExternal ? d.accountId : d.fromAccountId;
      return {
        accountId,
        activityDate: d.activityDate,
        amount: d.amount ?? undefined,
        sourceAmount: d.sourceAmount ?? d.amount ?? undefined,
        destinationAmount: d.destinationAmount ?? d.sourceAmount ?? d.amount ?? undefined,
        sourceCurrency: d.sourceCurrency,
        destinationCurrency: d.destinationCurrency,
        assetId: d.assetId ?? undefined,
        ...selectedExistingAsset(d.assetId, d.existingAssetId, d.symbolInstrumentType),
        quantity: d.quantity ?? undefined,
        unitPrice: d.unitPrice ?? undefined,
        comment: d.comment ?? undefined,
        description: d.description,
        subtype: d.subtype ?? null,
        currency: d.currency,
        fxRate: d.fxRate,
        quoteMode: d.quoteMode,
        exchangeMic: d.exchangeMic ?? undefined,
        symbolQuoteCcy: d.symbolQuoteCcy ?? undefined,
        symbolInstrumentType: d.symbolInstrumentType ?? undefined,
        assetMetadata: d.assetMetadata
          ? {
              name: d.assetMetadata.name ?? undefined,
              kind: d.assetMetadata.kind ?? undefined,
              exchangeMic: d.assetMetadata.exchangeMic ?? undefined,
              providerId: d.assetMetadata.providerId ?? undefined,
              providerSymbol: d.assetMetadata.providerSymbol ?? undefined,
            }
          : undefined,
        ...(d.isExternal && { metadata: { flow: { is_external: true } } }),
      };
    },
  },

  SPLIT: {
    component: SplitForm as ComponentType<ActivityFormComponentProps<ActivityFormValues>>,
    activityType: ActivityType.SPLIT,
    getDefaults: (activity, accounts) => ({
      ...getBaseDefaults(activity, accounts),
      symbol: activity?.assetSymbol ?? activity?.assetId ?? "",
      ...storedAssetIdentity(activity),
      splitRatio: absNum(activity?.amount),
      // Advanced options
      currency: activity?.currency,
      subtype: activity?.subtype ?? null,
      exchangeMic: activity?.exchangeMic,
    }),
    toPayload: (data) => {
      const d = data as SplitFormValues;
      return {
        accountId: d.accountId,
        activityDate: d.activityDate,
        assetId: d.symbol,
        ...selectedExistingAsset(d.symbol, d.existingAssetId, d.symbolInstrumentType),
        amount: d.splitRatio,
        fxRate: d.fxRate,
        comment: d.comment,
        description: d.description,
        subtype: d.subtype ?? null,
        currency: d.currency,
        exchangeMic: d.exchangeMic ?? undefined,
        symbolQuoteCcy: d.symbolQuoteCcy ?? undefined,
        symbolInstrumentType: d.symbolInstrumentType ?? undefined,
        assetMetadata: d.assetMetadata
          ? {
              name: d.assetMetadata.name ?? undefined,
              kind: d.assetMetadata.kind ?? undefined,
              exchangeMic: d.assetMetadata.exchangeMic ?? undefined,
              providerId: d.assetMetadata.providerId ?? undefined,
              providerSymbol: d.assetMetadata.providerSymbol ?? undefined,
            }
          : undefined,
      };
    },
  },

  FEE: {
    component: FeeForm as ComponentType<ActivityFormComponentProps<ActivityFormValues>>,
    activityType: ActivityType.FEE,
    getDefaults: (activity, accounts) => ({
      ...getBaseDefaults(activity, accounts),
      // The charge may be stored in `fee` (imported rows) or `amount`. Surface it
      // with the backend's charge precedence (fee → amount) so editing shows the
      // value that is actually displayed and booked.
      amount: absNum(activity?.fee) || absNum(activity?.amount),
      // Advanced options
      currency: activity?.currency,
      // Seed only a valid rate: a legacy 0 stays out of the form, so saving leaves it untouched.
      fxRate: Number(activity?.fxRate) > 0 ? Number(activity?.fxRate) : undefined,
      subtype: activity?.subtype ?? null,
    }),
    toPayload: (data) => {
      const d = data as FeeFormValues;
      return {
        fxRate: d.fxRate,
        accountId: d.accountId,
        activityDate: d.activityDate,
        amount: d.amount,
        // Normalize the charge into `amount` and reset any legacy `fee` to zero so
        // the backend's charge precedence (fee → amount) books the edited amount.
        fee: 0,
        comment: d.comment,
        description: d.description,
        subtype: d.subtype,
        currency: d.currency,
      };
    },
  },

  INTEREST: {
    component: InterestForm as ComponentType<ActivityFormComponentProps<ActivityFormValues>>,
    activityType: ActivityType.INTEREST,
    getDefaults: (activity, accounts) => ({
      ...getBaseDefaults(activity, accounts),
      symbol: activity?.assetSymbol ?? activity?.assetId ?? null,
      ...storedAssetIdentity(activity),
      amount: absNum(activity?.amount),
      tax: absNum(activity?.tax) || undefined,
      ...chargeLineDefaults(activity, ["tax"]),
      unitPrice: absNum(activity?.unitPrice),
      quantity: absNum(activity?.quantity),
      // Advanced options
      currency: activity?.currency,
      fxRate: (activity?.fxRate ?? undefined) as unknown as number | undefined,
      subtype: activity?.subtype ?? null,
      exchangeMic: activity?.exchangeMic,
    }),
    toPayload: (data) => {
      const d = data as InterestFormValues;
      const isStakingReward = d.subtype === ACTIVITY_SUBTYPES.STAKING_REWARD;
      return {
        accountId: d.accountId,
        activityDate: d.activityDate,
        assetId: d.symbol?.trim() || undefined,
        ...selectedExistingAsset(d.symbol, d.existingAssetId, d.symbolInstrumentType),
        amount: d.amount,
        tax: d.tax,
        unitPrice: isStakingReward ? d.unitPrice : null,
        quantity: isStakingReward ? d.quantity : null,
        comment: d.comment,
        description: d.description,
        subtype: d.subtype,
        currency: d.currency,
        fxRate: d.fxRate,
        exchangeMic: d.exchangeMic ?? undefined,
        symbolQuoteCcy: d.symbolQuoteCcy ?? undefined,
        symbolInstrumentType: d.symbolInstrumentType ?? undefined,
        assetMetadata: d.assetMetadata
          ? {
              name: d.assetMetadata.name ?? undefined,
              kind: d.assetMetadata.kind ?? undefined,
              exchangeMic: d.assetMetadata.exchangeMic ?? undefined,
              providerId: d.assetMetadata.providerId ?? undefined,
              providerSymbol: d.assetMetadata.providerSymbol ?? undefined,
            }
          : undefined,
        ...metadataPatch(chargeLinesMetadata(d)),
      };
    },
  },

  CREDIT: {
    component: CreditForm as ComponentType<ActivityFormComponentProps<ActivityFormValues>>,
    activityType: ActivityType.CREDIT,
    getDefaults: (activity, accounts) => ({
      ...getBaseDefaults(activity, accounts),
      amount: absNum(activity?.amount),
      currency: activity?.currency,
      fxRate: activity?.fxRate == null ? undefined : Number(activity.fxRate),
      subtype: activity?.subtype ?? null,
    }),
    toPayload: (data) => {
      const d = data as CreditFormValues;
      return {
        accountId: d.accountId,
        activityDate: d.activityDate,
        amount: d.amount,
        comment: d.comment,
        description: d.description,
        currency: d.currency,
        fxRate: d.fxRate,
        subtype: d.subtype,
      };
    },
  },

  CONVERSION: {
    component: ConversionForm as ComponentType<ActivityFormComponentProps<ActivityFormValues>>,
    activityType: ActivityType.ADJUSTMENT,
    getDefaults: (activity, accounts) => {
      if (!activity?.id) {
        return {
          ...getBaseDefaults(activity, accounts),
          fromAssetId: "",
          toAssetId: "",
        };
      }
      // The edited row is one side; attachConversionCounterpart added the
      // other row's asset and units.
      const own = {
        assetId: activity.assetSymbol ?? activity.assetId ?? "",
        existingAssetId: activity.assetId ?? null,
        quantity: absNum(activity.quantity),
        currency: activity.currency ?? null,
      };
      const other = {
        assetId: activity.counterpartAssetSymbol ?? activity.counterpartAssetId ?? "",
        existingAssetId: activity.counterpartAssetId ?? null,
        quantity: absNum(activity.counterpartQuantity),
        currency: activity.counterpartCurrency ?? null,
      };
      const leaving = isLeavingConversionRow(activity);
      const [from, to] = leaving ? [own, other] : [other, own];
      // The form shows when the pair folds: at its first row.
      const base = getBaseDefaults(activity, accounts);
      return {
        ...base,
        activityDate: conversionFirstDate(activity) ?? base.activityDate,
        fromAssetId: from.assetId,
        fromExistingAssetId: from.existingAssetId,
        fromQuantity: from.quantity,
        fromCurrency: from.currency,
        toAssetId: to.assetId,
        toExistingAssetId: to.existingAssetId,
        toQuantity: to.quantity,
        toCurrency: to.currency,
      };
    },
    // Both rows are saved together by useActivityForm; this payload is the
    // leaving row's, for the config's shape.
    toPayload: (data) => {
      const d = data as ConversionFormValues;
      return {
        accountId: d.accountId,
        activityDate: d.activityDate,
        assetId: d.fromAssetId,
        quantity: d.fromQuantity,
        subtype: ACTIVITY_SUBTYPES.CONVERSION_OUT,
        comment: d.comment,
        description: d.description,
      };
    },
  },

  ADJUSTMENT: {
    component: AdjustmentForm as ComponentType<ActivityFormComponentProps<ActivityFormValues>>,
    activityType: ActivityType.ADJUSTMENT,
    getDefaults: (activity, accounts) => {
      const isSecurity = hasConcreteAdjustmentAsset(activity?.assetSymbol, activity?.assetId);
      return {
        ...getBaseDefaults(activity, accounts),
        adjustmentMode: isSecurity ? "securities" : "cash",
        amount: absNum(activity?.amount),
        assetId: isSecurity ? (activity?.assetSymbol ?? activity?.assetId ?? null) : null,
        quantity: isSecurity ? (absNum(activity?.quantity) ?? null) : null,
        unitPrice: isSecurity ? (absNum(activity?.unitPrice) ?? null) : null,
        currency: activity?.currency,
        fxRate: activity?.fxRate == null ? undefined : Number(activity.fxRate),
        subtype: activity?.subtype ?? null,
        quoteMode:
          activity?.assetQuoteMode === QuoteMode.MANUAL ? QuoteMode.MANUAL : QuoteMode.MARKET,
        exchangeMic: activity?.exchangeMic,
        symbolInstrumentType: activity?.instrumentType,
      };
    },
    toPayload: (data) => {
      const d = data as AdjustmentFormValues;
      const isSecurity = d.adjustmentMode === "securities";
      return {
        accountId: d.accountId,
        activityDate: d.activityDate,
        amount: d.amount ?? null,
        assetId: isSecurity ? d.assetId?.trim() || undefined : undefined,
        ...(isSecurity &&
          selectedExistingAsset(d.assetId, d.existingAssetId, d.symbolInstrumentType)),
        quantity: isSecurity ? (d.quantity ?? null) : null,
        unitPrice: isSecurity ? (d.unitPrice ?? null) : null,
        comment: d.comment,
        description: d.description,
        currency: d.currency,
        fxRate: d.fxRate,
        subtype: d.subtype ?? null,
        quoteMode: isSecurity ? d.quoteMode : undefined,
        exchangeMic: isSecurity ? (d.exchangeMic ?? undefined) : undefined,
        symbolQuoteCcy: isSecurity ? (d.symbolQuoteCcy ?? undefined) : undefined,
        symbolInstrumentType: isSecurity ? (d.symbolInstrumentType ?? undefined) : undefined,
        assetMetadata:
          isSecurity && d.assetMetadata
            ? {
                name: d.assetMetadata.name ?? undefined,
                kind: d.assetMetadata.kind ?? undefined,
                exchangeMic: d.assetMetadata.exchangeMic ?? undefined,
                providerId: d.assetMetadata.providerId ?? undefined,
                providerSymbol: d.assetMetadata.providerSymbol ?? undefined,
              }
            : undefined,
      };
    },
  },

  TAX: {
    component: TaxForm as ComponentType<ActivityFormComponentProps<ActivityFormValues>>,
    activityType: ActivityType.TAX,
    getDefaults: (activity, accounts) => ({
      ...getBaseDefaults(activity, accounts),
      // The charge may be stored in `tax`/`fee` (imported rows) or `amount`. Surface
      // it with the backend's charge precedence (tax → fee → amount) so editing shows
      // the value that is actually displayed and booked.
      amount: absNum(activity?.tax) || absNum(activity?.fee) || absNum(activity?.amount),
      // Advanced options
      currency: activity?.currency,
      // Seed only a valid rate: a legacy 0 stays out of the form, so saving leaves it untouched.
      fxRate: Number(activity?.fxRate) > 0 ? Number(activity?.fxRate) : undefined,
      subtype: activity?.subtype ?? null,
    }),
    toPayload: (data) => {
      const d = data as TaxFormValues;
      return {
        fxRate: d.fxRate,
        accountId: d.accountId,
        activityDate: d.activityDate,
        amount: d.amount,
        // Normalize the charge into `amount` and reset any legacy `tax`/`fee` to zero
        // so the backend's charge precedence (tax → fee → amount) books the edited amount.
        fee: 0,
        tax: 0,
        comment: d.comment,
        description: d.description,
        subtype: d.subtype,
        currency: d.currency,
      };
    },
  },
};

/**
 * Whether a stored activity type has an editor of its own.
 *
 * Not every persisted type does: sync writes needs-review rows as `UNKNOWN`,
 * which has no fields to edit because it carries no classification, so editing
 * one has to begin by choosing a type rather than by pinning the stored one.
 */
export function hasActivityForm(
  activityType: string | undefined,
): activityType is PickerActivityType {
  return !!activityType && activityType in ACTIVITY_FORM_CONFIG;
}
