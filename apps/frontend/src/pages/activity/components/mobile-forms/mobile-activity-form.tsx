import { DiscardChangesDialog } from "@/components/discard-changes-dialog";
import { isActivityEditCancelled } from "@/features/spending/components/activity-split-review-provider";
import { getTransferRate } from "../../hooks/use-internal-transfer-currencies";
import { logger } from "@/adapters";
import { buildAssetResolutionInput } from "@/lib/asset-resolution-input";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Form } from "@wealthfolio/ui/components/ui/form";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetFooter,
  SheetHeader,
  SheetTitle,
} from "@wealthfolio/ui/components/ui/sheet";
import {
  ACTIVITY_SUBTYPES,
  ActivityStatus,
  ActivityType,
  METADATA_CONTRACT_MULTIPLIER,
  QuoteMode,
} from "@/lib/constants";
import {
  editableNote,
  isAssetBackedIncomeSubtype,
  isSecuritiesTransfer,
  isSymbolRequired,
} from "@/lib/activity-utils";
import { buildOccSymbol, isValidOptionExpiration, parseOccSymbol } from "@/lib/occ-symbol";
import { generateId } from "@/lib/id";
import { currentMinute, normalizeCurrency } from "@/lib/utils";
import type { ActivityCreate, ActivityDetails, ActivityUpdate } from "@/lib/types";
import { zodResolver } from "@hookform/resolvers/zod";
import { useCallback, useMemo, useRef, useState } from "react";
import { useForm, type Resolver, type SubmitHandler } from "react-hook-form";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { toast } from "sonner";
import { useActivityMutations } from "../../hooks/use-activity-mutations";
import { isConversionActivity } from "../../utils/conversion-counterpart";
import type { PickerActivityType } from "../../config/activity-form-config";
import { mapActivityTypeToPicker } from "../../utils";
import { ActivityForm } from "../activity-form";
import { ActivityTypeField } from "../activity-type-field";
import { RelinkDuplicateResolutionPanel } from "@/features/wealthfolio-connect/components/relink-duplicate-resolution-panel";
import { CHANGEABLE_ACTIVITY_TYPES } from "../activity-type-picker";
import {
  CashActivityReclassification,
  CashReclassificationDialog,
  getTypeOnlyChange,
} from "../cash-activity-reclassification";
import { showValidationToast, type AccountSelectOption } from "../forms/fields";
import { createActivitySchemas, type NewActivityFormValues } from "../forms/schemas";
import type {
  OptionCurrencyConfirmation,
  OptionPremiumState,
} from "../forms/fields/option-contract-fields";
import type { IncomeAmountTypedLast } from "../forms/use-income-amounts";
import { calculateIncomeReceivedAmount } from "@/lib/activity-final-amount";
import { chargeLineDefaults, chargeLinesMetadata } from "@/lib/activity-charges";
import { MobileActivitySteps } from "./mobile-activity-steps";
import {
  getMobileActivityAssetId,
  hasStoredCustomTradeAmount,
  mobileChargeLineCategories,
} from "./mobile-activity-utils";
import { Spinner } from "@wealthfolio/ui";
import { useEffectOnChange } from "@/hooks/use-effect-on-change";

interface MobileActivityFormProps {
  accounts: AccountSelectOption[];
  /**
   * Full active-account list for transfers. A transfer can target any account,
   * including spending/saving accounts the Spending split hides from `accounts`.
   */
  transferAccounts?: AccountSelectOption[];
  activity?: Partial<ActivityDetails>;
  open?: boolean;
  onClose?: () => void;
  startOnDetails?: boolean;
  /** Restricts the types "Change type" offers. Defaults to all types. */
  allowedTypes?: readonly string[];
}

export interface TransferValidationInput {
  activityType: string;
  accountId?: string;
  transferMode?: string;
  isExternal?: boolean;
  direction?: string;
  toAccountId?: string;
  amount?: number | null;
  sourceAmount?: number | null;
  destinationAmount?: number | null;
  sourceCurrency?: string | null;
  destinationCurrency?: string | null;
  assetId?: string | null;
  quantity?: number | null;
  unitPrice?: number | null;
}

export interface TransferValidationError {
  field: string;
  message: string;
}

const TRADE_ACTIVITY_TYPES: readonly string[] = [ActivityType.BUY, ActivityType.SELL];
const TRANSFER_ACTIVITY_TYPES: readonly string[] = [
  ActivityType.TRANSFER_IN,
  ActivityType.TRANSFER_OUT,
];
const MOBILE_ACTIVITY_TYPES: readonly string[] = [
  ActivityType.BUY,
  ActivityType.SELL,
  ActivityType.DEPOSIT,
  ActivityType.WITHDRAWAL,
  ActivityType.INTEREST,
  ActivityType.DIVIDEND,
  ActivityType.SPLIT,
  ActivityType.TRANSFER_IN,
  ActivityType.TRANSFER_OUT,
  ActivityType.FEE,
  ActivityType.TAX,
  ActivityType.CREDIT,
  ActivityType.ADJUSTMENT,
];
const CASH_AMOUNT_ACTIVITY_TYPES: readonly string[] = [
  ActivityType.DEPOSIT,
  ActivityType.WITHDRAWAL,
  ActivityType.TRANSFER_IN,
  ActivityType.TRANSFER_OUT,
  ActivityType.CREDIT,
];
const INCOME_ACTIVITY_TYPES: readonly string[] = [ActivityType.DIVIDEND, ActivityType.INTEREST];

function isValidMobileActivityType(
  type: string | undefined,
): type is NewActivityFormValues["activityType"] {
  return type ? MOBILE_ACTIVITY_TYPES.includes(type) : false;
}

/**
 * Validates transfer-specific fields that the Zod schema doesn't enforce.
 * Returns null if valid, or the first error found.
 */
export function validateTransferFields(
  input: TransferValidationInput,
  t?: TFunction,
): TransferValidationError | null {
  const tr = (key: string, fallback: string) => (t ? t(key) : fallback);
  const isTransfer = TRANSFER_ACTIVITY_TYPES.includes(input.activityType);
  if (!isTransfer) return null;

  const mode = input.transferMode ?? "cash";
  const isExternal = input.isExternal ?? false;
  const direction = input.direction ?? "out";
  const isCash = mode === "cash";
  const isSecurities = mode === "securities";

  if (isCash && isExternal && (!input.amount || input.amount <= 0)) {
    return {
      field: "amount",
      message: tr("activity:form.err_enter_amount", "Please enter an amount."),
    };
  }

  if (isCash && !isExternal) {
    const sentAmount = input.sourceAmount ?? input.amount;
    if (!sentAmount || sentAmount <= 0) {
      return {
        field: Object.prototype.hasOwnProperty.call(input, "sourceAmount")
          ? "sourceAmount"
          : "amount",
        message: Object.prototype.hasOwnProperty.call(input, "sourceAmount")
          ? tr("activity:form.err_enter_sent_amount", "Please enter a sent amount.")
          : tr("activity:form.err_enter_amount", "Please enter an amount."),
      };
    }
    if (
      input.sourceCurrency &&
      input.destinationCurrency &&
      input.sourceCurrency !== input.destinationCurrency &&
      (!input.destinationAmount || input.destinationAmount <= 0)
    ) {
      return {
        field: "destinationAmount",
        message: tr("activity:form.err_enter_received_amount", "Please enter a received amount."),
      };
    }
  }

  if (isSecurities) {
    if (!input.assetId?.trim()) {
      return {
        field: "assetId",
        message: tr("activity:form.err_select_symbol", "Please select a symbol."),
      };
    }
    if (!input.quantity || input.quantity <= 0) {
      return {
        field: "quantity",
        message: tr("activity:form.err_enter_quantity", "Please enter a quantity."),
      };
    }
    if (isExternal && direction === "in" && (!input.unitPrice || input.unitPrice <= 0)) {
      return {
        field: "unitPrice",
        message: tr("activity:form.err_enter_cost_basis", "Please enter a cost basis."),
      };
    }
  }

  if (!isExternal && !input.toAccountId) {
    return {
      field: "toAccountId",
      message: tr(
        "activity:form.err_select_destination_account",
        "Please select a destination account.",
      ),
    };
  }

  if (isCash && !isExternal) {
    for (const field of ["sourceCurrency", "destinationCurrency"] as const) {
      if (!input[field]?.trim())
        return {
          field,
          message: tr("activity:form.err_currency_required", "Currency is required."),
        };
    }
  }

  if (!isExternal && input.accountId && input.accountId === input.toAccountId) {
    if (!isCash) {
      return {
        field: "toAccountId",
        message: tr(
          "activity:form.err_accounts_different",
          "Source and destination accounts must be different.",
        ),
      };
    }
    if (
      normalizeCurrency(input.sourceCurrency ?? undefined) ===
      normalizeCurrency(input.destinationCurrency ?? undefined)
    ) {
      return {
        field: "destinationCurrency",
        message: tr(
          "activity:form.err_same_account_currencies",
          "Choose different currencies for a same-account transfer.",
        ),
      };
    }
  }

  return null;
}

/**
 * Validates trade fields that the Zod schema doesn't enforce.
 * For options: requires all structured fields. For stocks/bonds: requires assetId.
 */
export function validateTradeFields(
  data: Record<string, unknown>,
  t: TFunction,
): TransferValidationError | null {
  const activityType = data.activityType as string;
  if (!TRADE_ACTIVITY_TYPES.includes(activityType)) return null;

  const assetType = (data.assetType as string) ?? "stock";

  if (assetType === "option") {
    if (!(data.underlyingSymbol as string)?.trim()) {
      return { field: "underlyingSymbol", message: t("activity:form.err_underlying_required") };
    }
    if (!data.strikePrice || Number(data.strikePrice) <= 0) {
      return { field: "strikePrice", message: t("activity:form.err_strike_required") };
    }
    if (!(data.expirationDate as string)?.trim()) {
      return { field: "expirationDate", message: t("activity:form.err_expiration_required") };
    }
    if (!isValidOptionExpiration(data.expirationDate)) {
      return { field: "expirationDate", message: t("activity:form.err_expiration_invalid") };
    }
    if (!data.optionType) {
      return { field: "optionType", message: t("activity:form.err_option_type_required") };
    }
    // Require an explicit Open/Close choice — matches the desktop option form.
    if (
      data.subtype !== ACTIVITY_SUBTYPES.POSITION_OPEN &&
      data.subtype !== ACTIVITY_SUBTYPES.POSITION_CLOSE
    ) {
      return { field: "subtype", message: t("activity:form.err_open_or_close") };
    }
  } else {
    if (!(data.assetId as string)?.trim()) {
      return { field: "assetId", message: t("activity:form.err_select_security") };
    }
  }

  return null;
}

function validateAssetBackedIncomeFields(
  data: Record<string, unknown>,
  t: TFunction,
): TransferValidationError | null {
  const activityType = data.activityType as string;
  const subtype = data.subtype as string | null | undefined;
  if (!isAssetBackedIncomeSubtype(activityType, subtype)) return null;

  if (!(data.assetId as string)?.trim()) {
    return {
      field: "assetId",
      message:
        subtype === ACTIVITY_SUBTYPES.STAKING_REWARD
          ? t("activity:form.err_select_reward_asset")
          : t("activity:form.err_select_symbol"),
    };
  }
  if (!data.quantity || Number(data.quantity) <= 0) {
    return { field: "quantity", message: t("activity:form.err_enter_received_quantity") };
  }
  const hasUnitPrice = Number(data.unitPrice) > 0;
  const hasAmount = Number(data.amount) > 0;
  if (!hasUnitPrice && !hasAmount) {
    return { field: "unitPrice", message: t("activity:form.err_enter_income_or_fmv") };
  }

  return null;
}

export function applyMobileIncomeUpdateClears(data: Record<string, unknown>, isUpdate: boolean) {
  if (!isUpdate) return;

  const activityType = typeof data.activityType === "string" ? data.activityType : "";
  if (activityType !== ActivityType.DIVIDEND && activityType !== ActivityType.INTEREST) return;
  if (data.subtype) return;
  if (isAssetBackedIncomeSubtype(activityType, data.subtype as string | null | undefined)) return;

  data.quantity = null;
  data.unitPrice = null;
}

function extractErrorMessage(error: unknown, t: TFunction): string {
  if (typeof error === "string" && error.trim()) return error;
  if (error instanceof Error && error.message.trim()) return error.message;
  if (error && typeof error === "object") {
    const raw = error as Record<string, unknown>;
    if (typeof raw.error === "string" && raw.error.trim()) return raw.error;
    if (typeof raw.message === "string" && raw.message.trim()) return raw.message;
  }
  return t("activity:mobile_form.save_failed_desc");
}

export function MobileActivityForm({
  accounts,
  transferAccounts,
  activity,
  open,
  onClose,
  startOnDetails,
  allowedTypes,
}: MobileActivityFormProps) {
  const { t } = useTranslation();
  // Sync stores a needs-review row as UNKNOWN, which has no editor here. Jumping
  // such a row straight to the details step renders a form with no type and no
  // way back, so the edit has to begin by choosing a type.
  const needsTypeSelection =
    Boolean(activity?.id) && !isValidMobileActivityType(activity?.activityType);
  const shouldStartOnDetails = Boolean(activity?.id || startOnDetails) && !needsTypeSelection;
  const initialStep = shouldStartOnDetails ? 2 : 1;
  const [currentStep, setCurrentStep] = useState(initialStep);
  // A conversion is two rows: the sheet form records and edits it.
  const [recordsConversion, setRecordsConversion] = useState(false);
  // The sheet form also changes a saved row's type. It belongs to the row it was opened for.
  const canChangeType =
    Boolean(activity?.id) && !needsTypeSelection && !isConversionActivity(activity);
  const storedType = mapActivityTypeToPicker(activity?.activityType, activity?.subtype);
  const [typeChange, setTypeChange] = useState<
    { activityId: string | undefined; type: PickerActivityType } | undefined
  >(undefined);
  // True when an existing stored total is custom or after the user types in
  // the amount field. Owned here so step navigation cannot reset it before
  // submit reads it.
  const amountWasEdited = useRef(false);
  // Which cash income amount (before tax or received) the user typed last;
  // owned here for the same reason.
  const incomeAmountTypedLast = useRef<IncomeAmountTypedLast>("gross");
  const premiumMarker = useRef<OptionPremiumState>(undefined);
  const optionCurrencyConfirmation = useRef<OptionCurrencyConfirmation>({
    needsConfirmation: false,
  });
  const {
    addActivityMutation,
    updateActivityMutation,
    saveActivitiesMutation,
    saveInternalTransferPairMutation,
  } = useActivityMutations(onClose);

  const defaultValues = useMemo<Partial<NewActivityFormValues>>(() => {
    // Derive transfer mode from existing activity data
    const isTransferType =
      activity?.activityType === ActivityType.TRANSFER_IN ||
      activity?.activityType === ActivityType.TRANSFER_OUT;
    const isSecurityTransferActivity =
      isTransferType &&
      isSecuritiesTransfer(activity?.activityType ?? "", activity?.assetSymbol, activity?.assetId);
    const initialTransferMode = isSecurityTransferActivity ? "securities" : "cash";
    const flowMetadata = activity?.metadata?.flow as { is_external?: boolean } | undefined;
    const initialIsExternal = isTransferType ? flowMetadata?.is_external === true : false;
    const editingTransferIn = activity?.activityType === ActivityType.TRANSFER_IN;
    const sourceAmount = editingTransferIn
      ? activity?.counterpartAmount
        ? Number(activity.counterpartAmount)
        : undefined
      : activity?.amount
        ? Number(activity.amount)
        : undefined;
    const destinationAmount = editingTransferIn
      ? activity?.amount
        ? Number(activity.amount)
        : undefined
      : activity?.counterpartAmount
        ? Number(activity.counterpartAmount)
        : activity?.amount
          ? Number(activity.amount)
          : undefined;
    const valuationRate =
      activity?.fxRate ?? (isSecurityTransferActivity ? activity?.counterpartFxRate : undefined);
    const fxRate = valuationRate ? Number(valuationRate) : undefined;

    // Detect option/bond activities for editing
    const isOptionActivity = activity?.instrumentType === "OPTION";
    const isBondActivity = activity?.instrumentType === "BOND";
    const parsedOcc = isOptionActivity ? parseOccSymbol(activity?.assetSymbol ?? "") : null;

    return {
      id: activity?.id,
      accountId:
        isTransferType && !initialIsExternal && editingTransferIn
          ? (activity?.counterpartAccountId ?? "")
          : (activity?.accountId ?? ""),
      activityType: isValidMobileActivityType(activity?.activityType)
        ? activity.activityType
        : undefined,
      amount: activity?.amount != null ? Number(activity.amount) : undefined,
      sourceAmount,
      destinationAmount,
      transferRate: getTransferRate(sourceAmount, destinationAmount),
      sourceCurrency: editingTransferIn
        ? (activity?.counterpartCurrency ?? activity?.currency)
        : activity?.currency,
      destinationCurrency: editingTransferIn
        ? activity?.currency
        : (activity?.counterpartCurrency ?? activity?.currency),
      quantity:
        isTransferType && !isSecurityTransferActivity
          ? undefined
          : activity?.quantity
            ? Number(activity.quantity)
            : undefined,
      unitPrice:
        isTransferType && !isSecurityTransferActivity
          ? undefined
          : activity?.unitPrice
            ? Number(activity.unitPrice)
            : undefined,
      // Saved charges arrive as strings: "0" opens empty too, so typing replaces it.
      fee: Number(activity?.fee) || undefined,
      tax: Number(activity?.tax) || undefined,
      ...chargeLineDefaults(activity, mobileChargeLineCategories(activity?.activityType)),
      comment: editableNote(activity?.comment, activity) ?? null,
      description: activity?.description ?? undefined,
      subtype: activity?.subtype ?? null,
      fxRate,
      assetId:
        isTransferType && !isSecurityTransferActivity
          ? undefined
          : getMobileActivityAssetId(activity),
      ...(activity?.activityType === ActivityType.SELL &&
        !isOptionActivity &&
        activity.assetId && { existingAssetId: activity.assetId }),
      activityDate: activity?.date ? new Date(activity.date) : currentMinute(),
      currency: activity?.currency ?? "",
      quoteMode:
        activity?.assetQuoteMode === QuoteMode.MANUAL ? QuoteMode.MANUAL : QuoteMode.MARKET,
      exchangeMic: activity?.exchangeMic,
      symbolInstrumentType: activity?.instrumentType ?? undefined,
      symbolQuoteCcy: activity?.assetQuoteCcy ?? activity?.currency ?? undefined,
      showCurrencySelect: false,
      ...(isTransferType && {
        transferMode: initialTransferMode,
        isExternal: initialIsExternal,
        direction: activity?.activityType === ActivityType.TRANSFER_IN ? "in" : "out",
        toAccountId: !initialIsExternal
          ? editingTransferIn
            ? (activity?.accountId ?? "")
            : (activity?.counterpartAccountId ?? "")
          : "",
      }),
      // Option defaults when editing an option activity
      ...(isOptionActivity && {
        assetType: "option" as const,
        assetKind: "OPTION",
        underlyingSymbol: parsedOcc?.underlying ?? "",
        strikePrice: parsedOcc?.strikePrice,
        expirationDate: parsedOcc?.expiration,
        optionType: parsedOcc?.optionType,
        contractMultiplier: Number(activity?.assetContractMultiplier) || 100,
      }),
      // Bond defaults when editing a bond activity
      ...(isBondActivity && {
        assetType: "bond" as const,
        assetKind: "BOND",
      }),
    };
  }, [activity]);

  const schema = useMemo(() => createActivitySchemas(t).newActivity, [t]);

  const form = useForm<NewActivityFormValues>({
    resolver: zodResolver(schema) as Resolver<NewActivityFormValues>,
    defaultValues: defaultValues as any,
  });
  const { reset: resetForm } = form;
  const reset = useCallback(
    (values: typeof defaultValues) => {
      premiumMarker.current = undefined;
      optionCurrencyConfirmation.current = { needsConfirmation: false };
      resetForm(values);
    },
    [resetForm],
  );
  const storedAmountIsCustom = useMemo(() => hasStoredCustomTradeAmount(activity), [activity]);

  useEffectOnChange(() => {
    if (!open) return;

    const nextDefaultValues = activity?.date
      ? defaultValues
      : { ...defaultValues, activityDate: currentMinute() };

    amountWasEdited.current = storedAmountIsCustom;
    incomeAmountTypedLast.current = "gross";
    reset(nextDefaultValues);
    setCurrentStep(shouldStartOnDetails ? 2 : 1);
    setRecordsConversion(false);
  }, [activity?.date, defaultValues, open, reset, shouldStartOnDetails, storedAmountIsCustom]);

  // Transfers may target any account (incl. spending/saving accounts the Spending
  // split hides from `accounts`), so widen the list once the type is a transfer.
  const watchedActivityType = form.watch("activityType");
  // A type switch re-purposes the amount field (cash total vs trade total):
  // whatever was typed belonged to the previous type, so amount ownership
  // resets and the calculated trade total takes over again. Without this, a
  // deposit amount typed before switching to BUY/SELL would be submitted as
  // an attested custom trade total. Only on a switch: a phone screen shown
  // again replays its effects, which would drop a total typed after the switch.
  useEffectOnChange(() => {
    if (!TRADE_ACTIVITY_TYPES.includes(watchedActivityType ?? "")) {
      optionCurrencyConfirmation.current = { needsConfirmation: false };
      const marker = premiumMarker.current;
      if (marker && marker !== "edited") {
        premiumMarker.current = undefined;
        form.setValue("unitPrice", undefined, { shouldDirty: true });
      }
    }
    if (form.getFieldState("activityType").isDirty) {
      amountWasEdited.current = false;
      const categories = mobileChargeLineCategories(watchedActivityType);
      if (!categories.includes("fee")) {
        form.setValue("feeLines", undefined, { shouldDirty: true });
      }
      if (!categories.includes("tax")) {
        form.setValue("taxLines", undefined, { shouldDirty: true });
      }
      // Dividend has no fee field; a previous type's fee must not stay hidden.
      if (watchedActivityType === ActivityType.DIVIDEND && (form.getValues("fee") ?? 0) !== 0) {
        form.setValue("fee", 0, { shouldDirty: true });
      }
    }
  }, [form, watchedActivityType]);
  const effectiveAccounts =
    transferAccounts && TRANSFER_ACTIVITY_TYPES.includes(watchedActivityType ?? "")
      ? transferAccounts
      : accounts;

  // Handle sheet close - reset form and step
  // Read during render so the form tracks them for the close check below.
  // A successful save resets the form and closes it itself; a failed one keeps the input.
  const { dirtyFields } = form.formState;
  const [confirmDiscard, setConfirmDiscard] = useState(false);
  const [unconfirmedType, setUnconfirmedType] = useState<PickerActivityType | undefined>(undefined);
  // Kept while its confirmation closes, so the text doesn't change on the way out.
  const [typeOnlyChange, setTypeOnlyChange] = useState<
    { label: string; target: string } | undefined
  >(undefined);
  const [confirmsTypeOnlyChange, setConfirmsTypeOnlyChange] = useState(false);
  const closeSheet = () => {
    setCurrentStep(shouldStartOnDetails ? 2 : 1);
    reset(defaultValues);
    onClose?.();
  };
  const handleOpenChange = (isOpen: boolean, details?: { reason: string; cancel: () => void }) => {
    if (isOpen) {
      onClose?.();
      return;
    }
    // Escape (Android's Back) on the details step goes back to the type step, as
    // the footer's Back does, instead of closing the sheet. Not while a save runs:
    // its success resets the form, which would drop a type picked meanwhile.
    const canStepBack = currentStep > 1 && !shouldStartOnDetails && !isLoading;
    if (details?.reason === "escape-key" && canStepBack) {
      details.cancel();
      handleBack();
      return;
    }
    // Picking the type of a new activity alone is not worth asking about; anything
    // typed after it is, and so is changing an existing activity's type.
    const hasUnsavedInput = Object.keys(dirtyFields).some(
      (field) => Boolean(activity?.id) || field !== "activityType",
    );
    if (hasUnsavedInput) {
      setConfirmDiscard(true);
      return;
    }
    closeSheet();
  };

  // The sheet form starts from the saved row, so what was typed here would be lost.
  const openTypeChange = (type: PickerActivityType) => {
    reset(defaultValues);
    amountWasEdited.current = storedAmountIsCustom;
    incomeAmountTypedLast.current = "gross";
    setTypeChange({ activityId: activity?.id, type });
  };
  const accountType = accounts.find(
    (account) => account.value === activity?.accountId,
  )?.accountType;
  const handleTypeChange = (type: PickerActivityType) => {
    // A cash row and a transfer hold the same fields, so only the type has to change.
    const target = getTypeOnlyChange(activity, accountType, type);
    if (target) {
      const picked = CHANGEABLE_ACTIVITY_TYPES.find((option) => option.value === type);
      setTypeOnlyChange({ label: picked ? t(picked.labelKey) : type, target });
      setConfirmsTypeOnlyChange(true);
    } else if (Object.keys(dirtyFields).length > 0) setUnconfirmedType(type);
    else openTypeChange(type);
  };

  const isLoading =
    addActivityMutation.isPending ||
    updateActivityMutation.isPending ||
    saveActivitiesMutation.isPending ||
    saveInternalTransferPairMutation.isPending;

  const onSubmit: SubmitHandler<NewActivityFormValues> = async (data) => {
    try {
      const {
        showCurrencySelect: _,
        transferMode: _tm,
        isExternal: _isExternal,
        direction: _direction,
        toAccountId: _toAccountId,
        transferRate: _transferRate,
        // Strip option-internal fields (not sent to backend)
        assetType: _assetType,
        underlyingSymbol: _underlying,
        strikePrice: _strike,
        expirationDate: _expiration,
        optionType: _optType,
        contractMultiplier: _multiplier,
        // Cash income's amount before tax is input only; the received amount is saved.
        grossAmount: _grossAmount,
        // Fee and tax lines are saved as metadata below.
        feeLines: _feeLines,
        taxLines: _taxLines,
        hadChargeLines: _hadChargeLines,
        chargeLinesLocked: _chargeLinesLocked,
        id,
        ...submitData
      } = data as any;
      const account = effectiveAccounts.find((a) => a.value === submitData.accountId);
      const isTransferActivity = TRANSFER_ACTIVITY_TYPES.includes(submitData.activityType);
      const isSecuritiesTransfer = isTransferActivity && (_tm ?? "cash") === "securities";
      const isAssetBackedIncome = isAssetBackedIncomeSubtype(
        submitData.activityType,
        submitData.subtype,
      );

      // Validate trade fields (assetId for stocks, option fields for options)
      const tradeError = validateTradeFields(data as any, t);
      if (tradeError) {
        form.setError(tradeError.field as any, { message: tradeError.message });
        return;
      }

      const assetIncomeError = validateAssetBackedIncomeFields(submitData, t);
      if (assetIncomeError) {
        form.setError(assetIncomeError.field as any, { message: assetIncomeError.message });
        return;
      }

      // The schema drops the input-only amount before tax, so read the form.
      // Interest shows a fee next to the tax here, and it comes off too.
      const receivedBeforeClamp = calculateIncomeReceivedAmount({
        grossAmount: form.getValues("grossAmount" as any),
        tax: submitData.tax,
        fee: submitData.activityType === ActivityType.INTEREST ? submitData.fee : undefined,
      });
      if (receivedBeforeClamp !== undefined && receivedBeforeClamp < 0) {
        form.setError("tax", { message: t("activity:form.err_charges_exceed_amount_before_tax") });
        return;
      }

      // For options: build OCC symbol from structured fields
      if (_assetType === "option" && _underlying && _strike && _expiration && _optType) {
        const occSymbol = buildOccSymbol(_underlying, _expiration, _optType, _strike);
        submitData.assetId = occSymbol;
        submitData.existingAssetId = undefined;
        submitData.symbolInstrumentType = "OPTION";
        submitData.assetMetadata = {
          name: `${_underlying.toUpperCase()} ${_expiration} ${_optType} ${_strike}`,
          kind: "OPTION",
        };
        if (_multiplier != null && _multiplier !== 100) {
          submitData.metadata = {
            ...submitData.metadata,
            [METADATA_CONTRACT_MULTIPLIER]: _multiplier,
          };
        }
      }

      // For bonds: set instrument type
      if (_assetType === "bond") {
        submitData.symbolInstrumentType = submitData.symbolInstrumentType ?? "BOND";
      }

      // Only the types that show a lines editor save its lines.
      const chargeCategories = mobileChargeLineCategories(submitData.activityType);
      const chargesPatch =
        chargeCategories.length > 0
          ? chargeLinesMetadata({
              feeLines: chargeCategories.includes("fee") ? _feeLines : undefined,
              taxLines: chargeCategories.includes("tax") ? _taxLines : undefined,
              hadChargeLines: _hadChargeLines,
              chargeLinesLocked: _chargeLinesLocked,
            })
          : undefined;
      if (chargesPatch) {
        submitData.metadata = { ...submitData.metadata, ...chargesPatch };
      }

      // Ensure symbolQuoteCcy is set — manual/custom symbols leave it undefined
      if (!submitData.symbolQuoteCcy && submitData.currency) {
        submitData.symbolQuoteCcy = submitData.currency;
      }

      // Validate transfer-specific required fields (not enforced by the schema)
      const transferError = validateTransferFields(
        {
          activityType: submitData.activityType,
          accountId: submitData.accountId,
          transferMode: _tm,
          isExternal: _isExternal,
          direction: _direction,
          toAccountId: _toAccountId,
          amount: submitData.amount,
          sourceAmount: submitData.sourceAmount,
          destinationAmount: submitData.destinationAmount,
          sourceCurrency: submitData.sourceCurrency,
          destinationCurrency: submitData.destinationCurrency,
          assetId: submitData.assetId,
          quantity: submitData.quantity,
          unitPrice: submitData.unitPrice,
        },
        t,
      );
      if (transferError) {
        form.setError(transferError.field as any, { message: transferError.message });
        return;
      }

      const transferIsExternal = isTransferActivity ? (_isExternal ?? false) : false;

      // Internal transfer: create paired TRANSFER_OUT + TRANSFER_IN activities
      if (isTransferActivity && !transferIsExternal && _toAccountId) {
        const fromAccount = account;
        const toAccount = effectiveAccounts.find((a) => a.value === _toAccountId);

        if (!isSecuritiesTransfer) {
          const sourceAmount = submitData.sourceAmount ?? submitData.amount;
          const sourceCurrency = submitData.sourceCurrency ?? fromAccount?.currency;
          const destinationCurrency =
            submitData.destinationCurrency ?? toAccount?.currency ?? sourceCurrency;
          const destinationAmount =
            sourceCurrency === destinationCurrency
              ? sourceAmount
              : (submitData.destinationAmount ??
                (sourceAmount && _transferRate ? sourceAmount * _transferRate : undefined));

          if (!sourceAmount || !destinationAmount || !sourceCurrency || !destinationCurrency) {
            throw new Error(t("activity:mobile_form.err_transfer_amount_currencies"));
          }

          const transferOutId =
            activity?.transferOutId ??
            (activity?.activityType === ActivityType.TRANSFER_OUT
              ? activity.id
              : activity?.counterpartActivityId);
          const transferInId =
            activity?.transferInId ??
            (activity?.activityType === ActivityType.TRANSFER_IN
              ? activity.id
              : activity?.counterpartActivityId);

          if (id && (!transferOutId || !transferInId)) {
            throw new Error(t("activity:mobile_form.err_link_before_internal"));
          }

          await saveInternalTransferPairMutation.mutateAsync({
            editedActivityId: id,
            transferOutId: id ? transferOutId : undefined,
            transferInId: id ? transferInId : undefined,
            fromAccountId: submitData.accountId,
            toAccountId: _toAccountId,
            activityDate: submitData.activityDate,
            sourceAmount,
            destinationAmount,
            sourceCurrency,
            destinationCurrency,
            notes: submitData.comment ?? null,
            description: submitData.description,
            transferMode: "cash",
          });

          reset(defaultValues);
          setCurrentStep(initialStep);
          return;
        }

        // Extract symbol-related and fxRate fields from flat form data
        const {
          assetId,
          existingAssetId,
          fxRate,
          exchangeMic,
          quoteMode,
          symbolQuoteCcy,
          symbolInstrumentType,
          assetMetadata,
          description,
          ...sharedFields
        } = submitData as Record<string, unknown>;

        // Strip asset/amount fields based on transfer mode
        if (!isSecuritiesTransfer) {
          delete sharedFields.quantity;
          delete sharedFields.unitPrice;
        } else {
          delete sharedFields.amount;
        }

        // Build nested asset object for securities transfers
        const assetInput: ActivityCreate["asset"] =
          isSecuritiesTransfer && assetId
            ? buildAssetResolutionInput({
                id: existingAssetId as string | undefined,
                symbol: assetId as string,
                exchangeMic: exchangeMic as string | undefined,
                quoteMode: quoteMode as string | undefined,
                quoteCcy: symbolQuoteCcy as string | undefined,
                instrumentType: symbolInstrumentType as string | undefined,
                name: (assetMetadata as { name?: string })?.name,
                kind: (assetMetadata as { kind?: string })?.kind,
                providerId: (assetMetadata as { providerId?: string })?.providerId,
                providerSymbol: (assetMetadata as { providerSymbol?: string })?.providerSymbol,
              })
            : undefined;

        if (id) {
          const transferOutId =
            activity?.transferOutId ??
            (activity?.activityType === ActivityType.TRANSFER_OUT
              ? activity.id
              : activity?.counterpartActivityId);
          const transferInId =
            activity?.transferInId ??
            (activity?.activityType === ActivityType.TRANSFER_IN
              ? activity.id
              : activity?.counterpartActivityId);

          if (!transferOutId || !transferInId) {
            throw new Error(t("activity:mobile_form.err_internal_securities_both_legs"));
          }

          const transferOutActivity: ActivityUpdate = {
            ...sharedFields,
            // Only the leg the form opened on: the other keeps its own text.
            ...(id === transferOutId && { description }),
            id: transferOutId,
            accountId: submitData.accountId,
            activityType: ActivityType.TRANSFER_OUT,
            currency: fromAccount?.currency,
            asset: assetInput,
          } as ActivityUpdate;

          const transferInActivity: ActivityUpdate = {
            ...sharedFields,
            ...(id === transferInId && { description }),
            id: transferInId,
            accountId: _toAccountId,
            activityType: ActivityType.TRANSFER_IN,
            currency: toAccount?.currency,
            asset: assetInput,
            fxRate: fxRate as ActivityUpdate["fxRate"],
          } as ActivityUpdate;

          await saveActivitiesMutation.mutateAsync({
            updates: [transferOutActivity, transferInActivity],
          });

          reset(defaultValues);
          setCurrentStep(initialStep);
          return;
        }

        const sourceGroupId = generateId("wf-transfer");

        const transferOutActivity: ActivityCreate = {
          ...sharedFields,
          description,
          accountId: submitData.accountId,
          activityType: ActivityType.TRANSFER_OUT,
          currency: fromAccount?.currency,
          sourceGroupId,
          asset: assetInput,
        } as ActivityCreate;

        const transferInActivity: ActivityCreate = {
          ...sharedFields,
          description,
          accountId: _toAccountId,
          activityType: ActivityType.TRANSFER_IN,
          currency: toAccount?.currency,
          sourceGroupId,
          asset: assetInput,
          fxRate: fxRate as ActivityCreate["fxRate"],
        } as ActivityCreate;

        await saveActivitiesMutation.mutateAsync({
          creates: [transferOutActivity, transferInActivity],
        });

        reset(defaultValues);
        setCurrentStep(initialStep);
        return;
      }

      const isCashAdjustment =
        submitData.activityType === ActivityType.ADJUSTMENT &&
        !submitData.assetId?.trim() &&
        submitData.amount != null;

      // Clear asset fields for cash activities so no asset resolution is attempted.
      if (
        (!isSymbolRequired(submitData.activityType) &&
          !isSecuritiesTransfer &&
          !isAssetBackedIncome) ||
        isCashAdjustment
      ) {
        delete (submitData as Record<string, unknown>).assetId;
        delete (submitData as Record<string, unknown>).quantity;
        delete (submitData as Record<string, unknown>).unitPrice;
        if (account && !submitData.currency) {
          submitData.currency = account.currency;
        }
      }
      applyMobileIncomeUpdateClears(submitData, Boolean(id));

      if ("quoteMode" in submitData && submitData.quoteMode === QuoteMode.MANUAL && account) {
        submitData.currency = submitData.currency ?? account.currency;
      }

      // Submit guard: always persist a non-empty activity currency.
      if (account && !submitData.currency?.trim()) {
        submitData.currency = account.currency;
      }

      // The preview is intentionally not the persistence authority. Let the
      // backend use the resolved asset multiplier unless the user explicitly
      // entered a trade total. Mirrors the desktop buy/sell forms.
      if (TRADE_ACTIVITY_TYPES.includes(submitData.activityType)) {
        if (!amountWasEdited.current) {
          const economicsChanged = [
            "quantity",
            "unitPrice",
            "fee",
            "tax",
            "contractMultiplier",
          ].some((field) => form.getFieldState(field as any).isDirty);
          if (!id || economicsChanged) {
            submitData.amount = undefined;
          }
        } else if (submitData.amount == null) {
          // The user cleared the total: null asks the backend to recalculate,
          // where omission would silently keep the old stored amount.
          submitData.amount = null;
        }
      }

      // A form save is a review: every field - including the total, typed or
      // calculated - is on screen when the user submits, so every form
      // submission attests. Drafts are the exception: they stay in their
      // review queue until explicitly approved and posted.
      if (activity?.status !== ActivityStatus.DRAFT) {
        (submitData as { needsReview?: boolean }).needsReview = false;
      }

      if (id) {
        // A transfer's empty fee is left out so a pair keeps both legs' fees, but
        // an external transfer is one record: a fee the user cleared saves as 0,
        // where omission would keep the old fee.
        if (
          transferIsExternal &&
          submitData.fee === undefined &&
          form.getFieldState("fee").isDirty
        ) {
          submitData.fee = 0;
        }
        const wasAssetBackedIncome = isAssetBackedIncomeSubtype(
          activity?.activityType ?? "",
          activity?.subtype,
        );
        const currentAssetId =
          wasAssetBackedIncome && !isAssetBackedIncome ? undefined : activity?.assetId;
        const clearAsset = Boolean(
          activity?.assetId && wasAssetBackedIncome && !isAssetBackedIncome,
        );

        await updateActivityMutation.mutateAsync({
          id,
          ...submitData,
          currentAssetId,
          clearAsset,
        } as NewActivityFormValues & {
          id: string;
          currentAssetId?: string;
          clearAsset?: boolean;
        });
      } else {
        await addActivityMutation.mutateAsync(submitData);
      }

      // Reset form and step after successful submission
      reset(defaultValues);
      setCurrentStep(initialStep);
    } catch (error) {
      if (isActivityEditCancelled(error)) return;
      const message = extractErrorMessage(error, t);
      toast.error(t("activity:mobile_form.save_failed"), { description: message });
      // The form values are the user's financial data; keep them out of the log.
      logger.error(`Mobile Activity Form Submit Error (${data.activityType}): ${message}`);
      return;
    }
  };
  const handleValidatedSubmit = form.handleSubmit(onSubmit, (errors) => {
    showValidationToast(errors, form.getValues);
  });

  const handleNext = async () => {
    const fields = getFieldsForStep(currentStep);
    // @ts-expect-error - field names are validated dynamically based on activity type
    const isValid = await form.trigger(fields);

    if (isValid) {
      setCurrentStep((prev) => Math.min(prev + 1, 2));
    }
  };

  const handleBack = () => {
    if (optionCurrencyConfirmation.current.confirmed) {
      optionCurrencyConfirmation.current = { needsConfirmation: false };
    }
    setCurrentStep((prev) => Math.max(prev - 1, 1));
  };

  const getFieldsForStep = (step: number): string[] => {
    switch (step) {
      case 1:
        return ["activityType"];
      case 2: {
        const activityType = form.watch("activityType");
        const assetType = (form.getValues() as any).assetType ?? "stock";
        const baseFields = ["accountId", "activityDate"];
        if (TRADE_ACTIVITY_TYPES.includes(activityType ?? "")) {
          // Options: validate underlying instead of assetId (OCC built at submit)
          if (assetType === "option") {
            return [
              ...baseFields,
              "underlyingSymbol",
              "quantity",
              "unitPrice",
              "fee",
              "tax",
              "amount",
            ];
          }
          return [...baseFields, "assetId", "quantity", "unitPrice", "fee", "tax", "amount"];
        }
        if (CASH_AMOUNT_ACTIVITY_TYPES.includes(activityType ?? "")) {
          if (
            TRANSFER_ACTIVITY_TYPES.includes(activityType ?? "") &&
            form.getValues("transferMode" as any) === "cash" &&
            form.getValues("isExternal" as any) !== true
          ) {
            const sourceCurrency = form.getValues("sourceCurrency" as any);
            const destinationCurrency = form.getValues("destinationCurrency" as any);
            return sourceCurrency && destinationCurrency && sourceCurrency !== destinationCurrency
              ? [...baseFields, "toAccountId", "sourceAmount", "destinationAmount", "transferRate"]
              : [...baseFields, "toAccountId", "sourceAmount"];
          }
          return [...baseFields, "amount", "fee"];
        }
        if (INCOME_ACTIVITY_TYPES.includes(activityType ?? "")) {
          const subtype = form.getValues("subtype");
          if (isAssetBackedIncomeSubtype(activityType ?? "", subtype)) {
            return [...baseFields, "assetId", "quantity", "unitPrice", "amount", "tax"];
          }
          return activityType === ActivityType.DIVIDEND
            ? [...baseFields, "assetId", "amount", "tax"]
            : [...baseFields, "amount", "tax"];
        }
        if (activityType === ActivityType.ADJUSTMENT) {
          const assetId = form.getValues("assetId");
          const amount = form.getValues("amount");
          const isCashAdjustment = !!activity?.id && !assetId?.trim() && amount != null;
          return [...baseFields, isCashAdjustment ? "amount" : "assetId"];
        }
        return ["amount", ...baseFields];
      }
      default:
        return [];
    }
  };

  if (recordsConversion || isConversionActivity(activity)) {
    return (
      <ActivityForm
        accounts={accounts}
        transferAccounts={transferAccounts}
        activity={
          recordsConversion
            ? {
                ...activity,
                activityType: ActivityType.ADJUSTMENT,
                subtype: ACTIVITY_SUBTYPES.CONVERSION_OUT,
              }
            : activity
        }
        open={open}
        onClose={() => {
          setRecordsConversion(false);
          onClose?.();
        }}
        hidePicker={recordsConversion}
      />
    );
  }

  if (canChangeType && typeChange && typeChange.activityId === activity?.id) {
    return (
      <ActivityForm
        accounts={accounts}
        transferAccounts={transferAccounts}
        activity={activity}
        open={open}
        onClose={() => {
          setTypeChange(undefined);
          onClose?.();
        }}
        allowedTypes={allowedTypes}
        phoneTypeChange={{ type: typeChange.type, onKeep: () => setTypeChange(undefined) }}
      />
    );
  }

  return (
    <>
      <Sheet open={open} onOpenChange={handleOpenChange}>
        <SheetContent
          side="bottom"
          className="mx-1 flex flex-col overflow-hidden rounded-t-4xl p-0 [--overlay-max-height:90dvh]"
        >
          <SheetHeader floating className="shrink-0 px-6 py-4">
            <div className="flex flex-col items-center space-y-2">
              <SheetTitle>
                {activity?.id
                  ? t("activity:mobile_update_activity")
                  : t("activity:mobile_add_activity")}
              </SheetTitle>
              {!shouldStartOnDetails && (
                <div className="flex gap-1.5">
                  {[1, 2].map((step) => (
                    <div
                      key={step}
                      className={`h-1.5 w-10 rounded-full transition-colors ${
                        step === currentStep
                          ? "bg-primary"
                          : step < currentStep
                            ? "bg-primary/50"
                            : "bg-muted"
                      }`}
                    />
                  ))}
                </div>
              )}
              {activity?.id ? (
                <SheetDescription>{t("activity:mobile_form.update_details")}</SheetDescription>
              ) : (
                // Always describe the dialog for a11y; the add flow shows step dots
                // instead of visible description text, so keep it screen-reader only.
                <SheetDescription className="sr-only">
                  {t("activity:mobile_form.add_details")}
                </SheetDescription>
              )}
            </div>
          </SheetHeader>

          {/* The header floats over this scroll area, which starts below it and is isolated
              so nothing in it shows above the header. The bottom
              scroll padding keeps the message under a field focused on Add Activity in view. */}
          <div className="isolate min-h-0 flex-auto scroll-pt-(--sheet-header-height) scroll-pb-12 overflow-y-auto pt-(--sheet-header-height)">
            {/* Each step pads itself: what scrolls it would cut its cards' shadows otherwise. */}
            <div>
              <div className="px-4 pt-4 empty:hidden">
                <RelinkDuplicateResolutionPanel activity={activity} onResolved={onClose} />
              </div>
              {/* The type field below covers this, except for a row that has no type yet. */}
              {!canChangeType && (
                <div className="px-4 pt-4 empty:hidden">
                  <CashActivityReclassification
                    activity={activity}
                    accountType={accountType}
                    onSuccess={onClose}
                    disabled={isLoading}
                  />
                </div>
              )}
              <Form {...form}>
                <form onSubmit={handleValidatedSubmit} className="flex flex-col">
                  <MobileActivitySteps
                    currentStep={currentStep}
                    accounts={effectiveAccounts}
                    isEditing={!!activity?.id}
                    originalActivity={activity}
                    needsTypeSelection={needsTypeSelection}
                    amountWasEdited={amountWasEdited}
                    incomeAmountTypedLast={incomeAmountTypedLast}
                    premiumMarker={premiumMarker}
                    optionCurrencyConfirmation={optionCurrencyConfirmation}
                    onSelectConversion={() => setRecordsConversion(true)}
                    typeField={
                      canChangeType && activity && storedType ? (
                        <ActivityTypeField
                          activity={activity}
                          accountType={accountType}
                          allowedTypes={allowedTypes}
                          value={storedType}
                          onChange={handleTypeChange}
                          disabled={isLoading}
                        />
                      ) : undefined
                    }
                  />
                </form>
              </Form>
            </div>
          </div>

          <SheetFooter className="shrink-0 border-t px-6 py-4 shadow-[0_-4px_6px_-1px_rgba(0,0,0,0.05)]">
            <div className="flex w-full gap-3">
              {currentStep > 1 && !shouldStartOnDetails && (
                <Button
                  type="button"
                  variant="outline"
                  size="default"
                  onClick={handleBack}
                  className="flex-1"
                >
                  <Icons.ArrowLeft className="me-2 h-4 w-4 rtl:rotate-180" />
                  {t("activity:mobile_back")}
                </Button>
              )}

              {currentStep < 2 ? (
                <Button
                  type="button"
                  size="default"
                  onClick={handleNext}
                  className="flex-1 font-medium"
                  disabled={!form.watch("activityType") && currentStep === 1}
                >
                  {t("activity:mobile_next")}
                  <Icons.ArrowRight className="ms-2 h-4 w-4 rtl:rotate-180" />
                </Button>
              ) : (
                <Button
                  type="button"
                  size="default"
                  onClick={handleValidatedSubmit}
                  className="flex-1 font-medium"
                  disabled={isLoading}
                >
                  {isLoading ? (
                    <Spinner className="me-2 h-4 w-4" />
                  ) : (
                    <Icons.Check className="me-2 h-4 w-4" />
                  )}
                  {activity?.id
                    ? t("activity:mobile_update_activity")
                    : t("activity:mobile_add_activity")}
                </Button>
              )}
            </div>
          </SheetFooter>
        </SheetContent>
      </Sheet>
      <DiscardChangesDialog
        open={confirmDiscard}
        onOpenChange={setConfirmDiscard}
        onDiscard={closeSheet}
      />
      <DiscardChangesDialog
        open={unconfirmedType !== undefined}
        onOpenChange={(isOpen) => {
          if (!isOpen) setUnconfirmedType(undefined);
        }}
        onDiscard={() => {
          if (unconfirmedType) openTypeChange(unconfirmedType);
        }}
      />
      {activity && typeOnlyChange && (
        <CashReclassificationDialog
          activity={activity}
          target={typeOnlyChange.target}
          title={t("activity:cash_reclassification.action", {
            type: typeOnlyChange.label,
          })}
          open={confirmsTypeOnlyChange}
          onOpenChange={setConfirmsTypeOnlyChange}
          onSuccess={closeSheet}
        />
      )}
    </>
  );
}
