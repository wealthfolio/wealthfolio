import { useHoldings } from "@/hooks/use-holdings";
import { useSettings } from "@/hooks/use-settings";
import { ACTIVITY_SUBTYPES, ActivityType, DECIMAL_PRECISION, QuoteMode } from "@/lib/constants";
import { cryptoMoneyDecimals } from "@/lib/currency-decimals";
import { buildOccSymbol, isValidOptionExpiration } from "@/lib/occ-symbol";
import { normalizeCurrency } from "@/lib/utils";
import { invalidTypeError, requiredError } from "@/lib/zod-errors";
import { zodResolver } from "@hookform/resolvers/zod";
import { useNumberFormatting, Spinner } from "@wealthfolio/ui";
import { Alert, AlertDescription } from "@wealthfolio/ui/components/ui/alert";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Checkbox } from "@wealthfolio/ui/components/ui/checkbox";
import { Label } from "@wealthfolio/ui/components/ui/label";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import type { TFunction } from "i18next";
import { useEffect, useId, useMemo, useRef } from "react";
import { useForm, type Resolver } from "react-hook-form";
import { ActivityFormProvider } from "./fields/activity-form-provider";
import { useTranslation } from "react-i18next";
import { z } from "zod";
import { useActivityCurrency } from "../../hooks/use-activity-currency";
import {
  AccountSelect,
  AdvancedOptionsSection,
  AmountInput,
  AssetTypeSelector,
  ChargeLinesField,
  createValidatedSubmit,
  DatePicker,
  FormSection,
  DescriptionInput,
  NotesInput,
  OptionContractFields,
  PositionIntentSelector,
  QuantityInput,
  StockTradeIntentSelector,
  SymbolSearch,
  TradeTotalInput,
  type AccountSelectOption,
  type AssetType,
} from "./fields";
import { createChargeLineFields, createChargeLinesRefinement } from "./schemas";
import { useTradeTotal } from "./use-trade-total";
import type { OptionPremiumState } from "./fields/option-contract-fields";

// Asset metadata schema for custom assets
const assetMetadataSchema = z
  .object({
    name: z.string().nullable().optional(),
    kind: z.string().nullable().optional(),
    exchangeMic: z.string().nullable().optional(),
    providerId: z.string().nullable().optional(),
    providerSymbol: z.string().nullable().optional(),
  })
  .optional();

// Translated message helper: uses `t` when provided (runtime UI),
// otherwise falls back to the English source string (static export / tests).
type MsgFn = TFunction | undefined;
const msg = (t: MsgFn, key: string, en: string) => (t ? t(key) : en);

// Zod schema factory for BuyForm validation. `t` is optional so the exported
// static schema keeps English messages (used by tests and type inference).
export const createBuyFormSchema = (t?: TFunction) =>
  z
    .object({
      assetType: z.enum(["stock", "option", "bond"]).default("stock"),
      assetKind: z.string().optional(),
      accountId: z.string().min(1, {
        message: msg(t, "activity:form.err_select_account", "Please select an account."),
      }),
      assetId: z.string().default(""),
      existingAssetId: z.string().nullable().optional(),
      activityDate: z.date({
        error: requiredError(msg(t, "activity:form.err_select_date", "Please select a date.")),
      }),
      quantity: z.coerce
        .number({
          error: invalidTypeError(
            msg(t, "activity:form.err_quantity_number", "Quantity must be a number."),
          ),
        })
        .positive({
          message: msg(t, "activity:form.err_quantity_gt_zero", "Quantity must be greater than 0."),
        }),
      unitPrice: z.coerce
        .number({
          error: invalidTypeError(
            msg(t, "activity:form.err_price_number", "Price must be a number."),
          ),
        })
        .positive({
          message: msg(t, "activity:form.err_price_gt_zero", "Price must be greater than 0."),
        }),
      amount: z.coerce
        .number()
        .min(0, {
          message: msg(t, "activity:form.err_amount_non_negative", "Amount must be non-negative."),
        })
        .optional(),
      fee: z.coerce
        .number({
          error: invalidTypeError(msg(t, "activity:form.err_fee_number", "Fee must be a number.")),
        })
        .min(0, {
          message: msg(t, "activity:form.err_fee_non_negative", "Fee must be non-negative."),
        })
        .default(0),
      tax: z.coerce
        .number({
          error: invalidTypeError(msg(t, "activity:form.err_tax_number", "Tax must be a number.")),
        })
        .min(0, {
          message: msg(t, "activity:form.err_tax_non_negative", "Tax must be non-negative."),
        })
        .default(0),
      comment: z.string().optional().nullable(),
      description: z.string().optional(),
      subtype: z.string().optional().nullable(),
      // Advanced options
      currency: z
        .string({ error: msg(t, "activity:form.err_currency_required", "Currency is required.") })
        .min(1, {
          message: msg(t, "activity:form.err_currency_required", "Currency is required."),
        }),
      fxRate: z.coerce
        .number({
          error: invalidTypeError(
            msg(t, "activity:form.err_fxrate_number", "FX Rate must be a number."),
          ),
        })
        .positive({
          message: msg(t, "activity:form.err_fxrate_positive", "FX Rate must be positive."),
        })
        .optional()
        .nullable(),
      // Internal fields
      quoteMode: z.enum([QuoteMode.MARKET, QuoteMode.MANUAL]).default(QuoteMode.MARKET),
      exchangeMic: z.string().nullable().optional(),
      symbolQuoteCcy: z.string().nullable().optional(),
      symbolInstrumentType: z.string().nullable().optional(),
      // Asset metadata for custom assets (name, etc.)
      assetMetadata: assetMetadataSchema,
      // Option-specific fields
      underlyingSymbol: z.string().optional(),
      strikePrice: z.coerce
        .number()
        .positive({
          message: msg(
            t,
            "activity:form.err_strike_gt_zero",
            "Strike price must be greater than 0.",
          ),
        })
        .optional(),
      expirationDate: z.string().optional(),
      optionType: z.enum(["CALL", "PUT"]).optional(),
      contractMultiplier: z.coerce
        .number({
          error: invalidTypeError(
            msg(t, "activity:form.err_multiplier_number", "Contract multiplier must be a number."),
          ),
        })
        .positive({
          message: msg(
            t,
            "activity:form.err_multiplier_gt_zero",
            "Contract multiplier must be greater than 0.",
          ),
        })
        .optional(),
      includeCashDeposit: z.boolean().default(false),
      // Fee and tax lines (metadata.charges)
      ...createChargeLineFields(t),
    })
    .superRefine(createChargeLinesRefinement(t))
    .superRefine((data, ctx) => {
      // Options build their symbol at submit time; stocks/bonds require it upfront
      if (data.assetType !== "option" && (!data.assetId || data.assetId.trim() === "")) {
        ctx.addIssue({
          code: z.ZodIssueCode.custom,
          message: msg(t, "activity:form.err_enter_symbol", "Please enter a symbol."),
          path: ["assetId"],
        });
      }
      // Option contracts require all 4 structured fields
      if (data.assetType === "option") {
        // Require an explicit Open/Close choice — never silently default the intent.
        if (
          data.subtype !== ACTIVITY_SUBTYPES.POSITION_OPEN &&
          data.subtype !== ACTIVITY_SUBTYPES.POSITION_CLOSE
        ) {
          ctx.addIssue({
            code: z.ZodIssueCode.custom,
            message: msg(
              t,
              "activity:form.err_open_or_close",
              "Select whether this opens or closes a position.",
            ),
            path: ["subtype"],
          });
        }
        if (!data.underlyingSymbol?.trim()) {
          ctx.addIssue({
            code: z.ZodIssueCode.custom,
            message: msg(
              t,
              "activity:form.err_underlying_required",
              "Underlying symbol is required.",
            ),
            path: ["underlyingSymbol"],
          });
        }
        if (!data.strikePrice || data.strikePrice <= 0) {
          ctx.addIssue({
            code: z.ZodIssueCode.custom,
            message: msg(t, "activity:form.err_strike_required", "Strike price is required."),
            path: ["strikePrice"],
          });
        }
        if (!data.expirationDate?.trim()) {
          ctx.addIssue({
            code: z.ZodIssueCode.custom,
            message: msg(
              t,
              "activity:form.err_expiration_required",
              "Expiration date is required.",
            ),
            path: ["expirationDate"],
          });
        }
        if (data.expirationDate?.trim() && !isValidOptionExpiration(data.expirationDate)) {
          ctx.addIssue({
            code: z.ZodIssueCode.custom,
            message: msg(
              t,
              "activity:form.err_expiration_invalid",
              "Enter a valid expiration date.",
            ),
            path: ["expirationDate"],
          });
        }
        if (!data.optionType) {
          ctx.addIssue({
            code: z.ZodIssueCode.custom,
            message: msg(t, "activity:form.err_option_type_required", "Option type is required."),
            path: ["optionType"],
          });
        }
      }
    });

// Zod schema for BuyForm validation (English messages; used by tests).
export const buyFormSchema = createBuyFormSchema();

export type BuyFormValues = z.infer<typeof buyFormSchema>;

interface BuyFormProps {
  accounts: AccountSelectOption[];
  defaultValues?: Partial<BuyFormValues>;
  onSubmit: (data: BuyFormValues) => void | Promise<void>;
  onCancel?: () => void;
  isLoading?: boolean;
  isEditing?: boolean;
  /** Asset currency (from selected symbol) for advanced options */
  assetCurrency?: string;
  allowCashDeposit?: boolean;
}

export function BuyForm({
  accounts,
  defaultValues,
  onSubmit,
  onCancel,
  isLoading = false,
  isEditing = false,
  assetCurrency,
  allowCashDeposit = !isEditing,
}: BuyFormProps) {
  const { t } = useTranslation(["activity"]);
  const formatting = useNumberFormatting();
  const { data: settings } = useSettings();
  // Several AI drafts can have a buy form open at once.
  const cashDepositId = useId();
  const baseCurrency = settings?.baseCurrency;

  const schema = useMemo(() => createBuyFormSchema(t), [t]);

  // Compute initial account and currency for defaultValues
  const initialAccountId =
    defaultValues?.accountId ?? (accounts.length === 1 ? accounts[0].value : "");
  const initialAccount = accounts.find((a) => a.value === initialAccountId);
  // Currency priority: provided default > normalized asset currency > account currency
  const initialCurrency =
    defaultValues?.currency?.trim() || assetCurrency?.trim() || initialAccount?.currency;

  const form = useForm<BuyFormValues>({
    resolver: zodResolver(schema) as Resolver<BuyFormValues>,
    mode: "onSubmit",
    defaultValues: {
      assetType: "stock",
      assetKind: undefined,
      accountId: initialAccountId,
      assetId: "",
      activityDate: (() => {
        const date = new Date();
        date.setHours(16, 0, 0, 0);
        return date;
      })(),
      quantity: undefined,
      unitPrice: undefined,
      amount: undefined,
      fee: undefined,
      tax: undefined,
      comment: null,
      subtype: null,
      fxRate: undefined,
      includeCashDeposit: false,
      quoteMode: QuoteMode.MARKET,
      exchangeMic: undefined,
      // Option defaults
      underlyingSymbol: undefined,
      strikePrice: undefined,
      expirationDate: undefined,
      optionType: "CALL",
      contractMultiplier: 100,
      ...defaultValues,
      currency: defaultValues?.currency?.trim() || initialCurrency,
    },
  });
  const premiumMarker = useRef<OptionPremiumState>(undefined);

  useActivityCurrency(form, accounts, { isEditing });

  const { watch, setValue } = form;
  const accountId = watch("accountId");
  const assetId = watch("assetId");
  const currency = watch("currency");
  const quoteMode = watch("quoteMode");
  const symbolQuoteCcy = watch("symbolQuoteCcy");

  // Set currency from account when account changes and currency is not yet set
  useEffect(() => {
    if (!currency && accountId) {
      const acct = accounts.find((a) => a.value === accountId);
      if (acct?.currency) setValue("currency", acct.currency);
    }
  }, [accountId, currency, accounts, setValue]);
  const assetType = watch("assetType") ?? "stock";
  const isManualAsset = quoteMode === QuoteMode.MANUAL;
  const isOption = assetType === "option";
  const isStock = assetType === "stock";
  const subtype = watch("subtype");

  // Reset the stock "Buy to Cover" intent when the selected symbol changes — a
  // cover intent for one symbol must not silently carry over to another.
  // SymbolSearch owns the assetId field and exposes no onChange, so we track the
  // previous value to fire only on an actual symbol switch (not on mount/edit).
  const prevAssetIdRef = useRef(assetId);
  useEffect(() => {
    if (prevAssetIdRef.current !== assetId) {
      if (isStock && subtype === ACTIVITY_SUBTYPES.POSITION_CLOSE) {
        setValue("subtype", null);
      }
      prevAssetIdRef.current = assetId;
    }
  }, [assetId, isStock, subtype, setValue]);
  const optionSubmitLabel =
    subtype === ACTIVITY_SUBTYPES.POSITION_CLOSE
      ? t("activity:form.button_buy_to_close")
      : subtype === ACTIVITY_SUBTYPES.POSITION_OPEN
        ? t("activity:form.button_buy_to_open")
        : t("activity:form.button_add_buy");
  const isStockCover = isStock && subtype === ACTIVITY_SUBTYPES.POSITION_CLOSE;
  const buySubmitLabel = isStockCover
    ? t("activity:form.button_buy_to_cover")
    : t("activity:form.button_add_buy");

  // Trade total calculation
  const symbolInstrumentType = watch("symbolInstrumentType");
  const optQuantity = watch("quantity");
  const optMultiplier = watch("contractMultiplier");
  const { isCustomAmount, onCustomChange, calculatedAmount, applyTradeTotal } = useTradeTotal({
    side: "buy",
    isEditing,
    defaultAmount: defaultValues?.amount,
    instrumentType: symbolInstrumentType ?? assetType,
    quantity: optQuantity,
    unitPrice: watch("unitPrice"),
    fee: watch("fee"),
    tax: watch("tax"),
    isOption,
    contractMultiplier: optMultiplier,
    currency,
  });

  const handleAssetTypeChange = (value: AssetType) => {
    if (value === "option") {
      setValue("quoteMode", QuoteMode.MARKET);
      setValue("assetKind", "OPTION");
      // No default position intent — the user must explicitly pick Open or Close.
      setValue("subtype", null);
    } else if (value === "bond") {
      setValue("quoteMode", QuoteMode.MARKET);
      setValue("assetKind", "BOND");
      setValue("subtype", null);
    } else {
      setValue("quoteMode", QuoteMode.MARKET);
      setValue("assetKind", undefined);
      setValue("subtype", null);
    }
    setValue("assetId", "");
    setValue("existingAssetId", undefined);
    setValue("exchangeMic", undefined);
    setValue("symbolQuoteCcy", undefined);
    setValue("symbolInstrumentType", undefined);
    setValue("assetMetadata", undefined);
  };

  const quantityLabel = isOption
    ? t("activity:form.label_contracts")
    : assetType === "bond"
      ? t("activity:form.label_bonds")
      : t("activity:form.label_quantity");
  const priceLabel = isOption
    ? t("activity:form.label_premium_share")
    : t("activity:form.label_price");
  // Get account currency from selected account
  const selectedAccount = useMemo(
    () => accounts.find((a) => a.value === accountId),
    [accounts, accountId],
  );
  const accountCurrency = selectedAccount?.currency;
  const moneyDecimals = cryptoMoneyDecimals(selectedAccount?.accountType, symbolInstrumentType);
  const assetCurrencyFromSymbol = normalizeCurrency(symbolQuoteCcy ?? undefined)?.toUpperCase();

  const { holdings, isComplete: holdingsComplete } = useHoldings({ type: "account", accountId });
  const currentHoldingQuantity = useMemo(() => {
    if (!assetId || !holdings) return 0;
    const holding = holdings.find(
      (h) => h.instrument?.symbol === assetId || h.instrument?.id === assetId || h.id === assetId,
    );
    return holding?.quantity ?? 0;
  }, [assetId, holdings]);
  const currentShortQuantity = currentHoldingQuantity < 0 ? Math.abs(currentHoldingQuantity) : 0;
  const isEditingCoverActivity =
    isEditing &&
    (defaultValues?.assetType ?? "stock") === "stock" &&
    defaultValues?.subtype === ACTIVITY_SUBTYPES.POSITION_CLOSE;
  const showBuyToCover =
    isStock && (currentShortQuantity > 0 || isStockCover || isEditingCoverActivity);
  const isCoverWithoutShort =
    holdingsComplete && !isEditing && isStockCover && !!assetId && currentShortQuantity === 0;
  const isBuyWhileShortWithoutCover =
    holdingsComplete &&
    !isEditing &&
    isStock &&
    !!assetId &&
    currentShortQuantity > 0 &&
    !isStockCover;
  const isCoverQuantityExcess =
    holdingsComplete &&
    !isEditing &&
    isStockCover &&
    !!assetId &&
    currentShortQuantity > 0 &&
    Number(optQuantity) > currentShortQuantity;

  const handleSubmit = createValidatedSubmit(form, async (data) => {
    applyTradeTotal(data as { amount?: number | null; needsReview?: boolean });
    // Ensure currency is set (required by backend) — fall back to account currency
    if (!data.currency && accountId) {
      data.currency = accounts.find((a) => a.value === accountId)?.currency ?? data.currency;
    }
    // Ensure symbolQuoteCcy is set — manual/custom symbols leave it undefined
    if (!data.symbolQuoteCcy && data.currency) {
      data.symbolQuoteCcy = data.currency;
    }
    // Stocks only use subtype for explicit Buy to Cover.
    if (data.assetType === "stock" && data.subtype !== ACTIVITY_SUBTYPES.POSITION_CLOSE) {
      data.subtype = null;
    }
    // For options: build OCC symbol from structured fields
    if (
      data.assetType === "option" &&
      data.underlyingSymbol &&
      data.strikePrice &&
      data.expirationDate &&
      data.optionType
    ) {
      const occSymbol = buildOccSymbol(
        data.underlyingSymbol,
        data.expirationDate,
        data.optionType,
        data.strikePrice,
      );
      data.assetId = occSymbol;
      data.existingAssetId = undefined;
      data.symbolInstrumentType = "OPTION";
      // subtype is required for options by the schema — no silent default here.
      data.assetMetadata = {
        ...data.assetMetadata,
        name: `${data.underlyingSymbol.toUpperCase()} ${data.expirationDate} ${data.optionType} ${data.strikePrice}`,
        kind: "OPTION",
      };
    }
    // For bonds: set instrument type
    if (data.assetType === "bond") {
      data.symbolInstrumentType = data.symbolInstrumentType ?? "BOND";
    }
    if (data.includeCashDeposit) {
      // The deposit of a converted buy is made in the account currency.
      (data as { accountCurrency?: string }).accountCurrency = accountCurrency;
    }
    await onSubmit(data);
  });

  return (
    <ActivityFormProvider {...form}>
      <form onSubmit={handleSubmit} className="space-y-4">
        <FormSection
          title={t("activity:form.section_asset_account")}
          action={
            !isEditing && (
              <AssetTypeSelector
                control={form.control}
                name="assetType"
                onValueChange={handleAssetTypeChange}
              />
            )
          }
        >
          {/* Symbol / Option Contract Fields */}
          {isOption ? (
            <OptionContractFields
              underlyingName="underlyingSymbol"
              strikePriceName="strikePrice"
              expirationDateName="expirationDate"
              optionTypeName="optionType"
              currencyName="currency"
              exchangeMicName="exchangeMic"
              quoteCcyName="symbolQuoteCcy"
              unitPriceName="unitPrice"
              premiumMarker={premiumMarker}
            />
          ) : (
            <>
              <SymbolSearch
                name="assetId"
                isManualAsset={isManualAsset}
                exchangeMicName="exchangeMic"
                quoteModeName="quoteMode"
                currencyName="currency"
                quoteCcyName="symbolQuoteCcy"
                instrumentTypeName="symbolInstrumentType"
                existingAssetIdName="existingAssetId"
                assetMetadataName="assetMetadata"
              />
              {/* Hidden fields to register assetMetadata for react-hook-form */}
              <input type="hidden" {...form.register("assetMetadata.name")} />
              <input type="hidden" {...form.register("assetMetadata.kind")} />
              <input type="hidden" {...form.register("symbolQuoteCcy")} />
              <input type="hidden" {...form.register("symbolInstrumentType")} />
              <input type="hidden" {...form.register("existingAssetId")} />
            </>
          )}

          <AccountSelect name="accountId" accounts={accounts} />
          <DatePicker name="activityDate" label={t("activity:field_date")} enableTime={true} />
        </FormSection>

        <FormSection
          title={t("activity:form.section_trade")}
          action={
            isOption ? (
              <PositionIntentSelector control={form.control} name="subtype" hideLabel />
            ) : showBuyToCover ? (
              <StockTradeIntentSelector
                control={form.control}
                name="subtype"
                side="buy"
                hideLabel
              />
            ) : null
          }
        >
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <div>
              <QuantityInput name="quantity" label={quantityLabel} />
              {/* Shares breakdown with click-to-edit multiplier */}
              {isOption && optQuantity && (
                <div className="text-muted-foreground mt-1.5 flex items-center gap-1 text-xs">
                  <span>
                    {t("activity:form.shares_count", {
                      count: Number(optQuantity) * (Number(optMultiplier) || 100),
                    })}
                  </span>
                  <span>·</span>
                  <input
                    type="number"
                    {...form.register("contractMultiplier", { valueAsNumber: true })}
                    readOnly={isEditing}
                    className="hover:border-input focus:border-input focus:bg-background focus:ring-ring h-5 w-14 rounded border border-transparent bg-transparent px-1 text-center text-xs tabular-nums focus:ring-1 focus:outline-none"
                    aria-label={t("activity:form.contract_multiplier")}
                  />
                  <span>x</span>
                </div>
              )}
              {isStock && currentShortQuantity > 0 && (
                <p className="text-muted-foreground mt-1.5 text-xs">
                  {t("activity:form.short_shares", { count: currentShortQuantity })}
                </p>
              )}
            </div>
            <AmountInput
              name="unitPrice"
              label={priceLabel}
              data-testid="price-input"
              maxDecimalPlaces={DECIMAL_PRECISION}
              currency={currency}
              onValueChange={() => {
                if (isOption || premiumMarker.current) premiumMarker.current = "edited";
              }}
            />
            <ChargeLinesField
              totalName="fee"
              linesName="feeLines"
              category="fee"
              label={t("activity:form.label_fee")}
              currency={currency}
              maxDecimalPlaces={moneyDecimals}
            />
            <ChargeLinesField
              totalName="tax"
              linesName="taxLines"
              category="tax"
              label={t("activity:form.label_tax")}
              currency={currency}
              maxDecimalPlaces={moneyDecimals}
            />
          </div>

          <TradeTotalInput
            side="buy"
            calculatedAmount={calculatedAmount}
            isCustom={isCustomAmount}
            onCustomChange={onCustomChange}
            currency={currency}
            maxDecimalPlaces={moneyDecimals}
          />

          {isBuyWhileShortWithoutCover && (
            <Alert variant="warning">
              <Icons.AlertTriangle />
              <AlertDescription>{t("activity:form.warn_buy_while_short")}</AlertDescription>
            </Alert>
          )}

          {isCoverWithoutShort && (
            <Alert variant="warning">
              <Icons.AlertTriangle />
              <AlertDescription>{t("activity:form.warn_cover_without_short")}</AlertDescription>
            </Alert>
          )}

          {isCoverQuantityExcess && (
            <Alert variant="warning">
              <Icons.AlertTriangle />
              <AlertDescription>
                {t("activity:form.warn_cover_quantity_excess", {
                  covering: formatting.formatDecimal(Number(optQuantity)),
                  short: formatting.formatDecimal(currentShortQuantity),
                })}
              </AlertDescription>
            </Alert>
          )}
        </FormSection>

        {/* Advanced options (currency, FX rate) and notes, collapsed by default */}
        <AdvancedOptionsSection
          title={t("activity:form.section_advanced_notes")}
          dashed
          currencyName="currency"
          fxRateName="fxRate"
          activityType={ActivityType.BUY}
          assetCurrency={assetCurrencyFromSymbol ?? normalizeCurrency(assetCurrency)}
          accountCurrency={accountCurrency}
          baseCurrency={baseCurrency}
          showSubtype={false}
        >
          <DescriptionInput />
          <NotesInput
            name="comment"
            label={t("activity:form.label_notes")}
            placeholder={t("activity:form.placeholder_note")}
          />
          {allowCashDeposit && (
            <div className="flex items-start gap-3 rounded-md border p-3">
              <Checkbox
                id={cashDepositId}
                disabled={isLoading}
                checked={watch("includeCashDeposit")}
                onCheckedChange={(checked) => setValue("includeCashDeposit", !!checked)}
              />
              <div className="grid gap-1.5 leading-none">
                <Label htmlFor={cashDepositId} className="text-sm font-medium">
                  {t("activity:form.include_cash_deposit")}
                </Label>
                <p className="text-muted-foreground text-xs">
                  {t("activity:form.include_cash_deposit_hint")}
                </p>
              </div>
            </div>
          )}
        </AdvancedOptionsSection>

        {/* Action Buttons */}
        <div className="flex justify-end gap-2">
          {onCancel && (
            <Button type="button" variant="outline" onClick={onCancel} disabled={isLoading}>
              {t("activity:cancel")}
            </Button>
          )}
          <Button type="submit" disabled={isLoading}>
            {isLoading && <Spinner className="me-2 h-4 w-4" />}
            {isEditing ? (
              <Icons.Check className="me-2 h-4 w-4" />
            ) : (
              <Icons.Plus className="me-2 h-4 w-4" />
            )}
            {isEditing
              ? t("activity:form.button_update")
              : isOption
                ? optionSubmitLabel
                : buySubmitLabel}
          </Button>
        </div>
      </form>
    </ActivityFormProvider>
  );
}
