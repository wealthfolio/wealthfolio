import { useSettings } from "@/hooks/use-settings";
import { ACTIVITY_SUBTYPES, ActivityType, DECIMAL_PRECISION } from "@/lib/constants";
import { cryptoMoneyDecimals } from "@/lib/currency-decimals";
import { zodResolver } from "@hookform/resolvers/zod";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Label } from "@wealthfolio/ui/components/ui/label";
import { RadioGroup, RadioGroupItem } from "@wealthfolio/ui/components/ui/radio-group";
import { useEffect, useMemo, useRef } from "react";
import { useTranslation } from "react-i18next";
import { useForm, type Resolver } from "react-hook-form";
import { ActivityFormProvider } from "./fields/activity-form-provider";
import { z } from "zod";
import type { TFunction } from "i18next";
import { useActivityCurrency } from "../../hooks/use-activity-currency";
import {
  AccountSelect,
  AdvancedOptionsSection,
  AmountInput,
  ChargeLinesField,
  createValidatedSubmit,
  DatePicker,
  FormSection,
  DescriptionInput,
  NotesInput,
  QuantityInput,
  SymbolSearch,
  type AccountSelectOption,
} from "./fields";
import { calculateIncomeFinalAmount } from "@/lib/activity-final-amount";
import { invalidTypeError, requiredError } from "@/lib/zod-errors";
import {
  assetMetadataSchema,
  createChargeLineFields,
  createChargeLinesRefinement,
} from "./schemas";
import { useIncomeAmounts } from "./use-income-amounts";
import { Spinner } from "@wealthfolio/ui";

// Non-UI sentinel for the "cash" income mode (not a DB value; internal only).
const INCOME_MODE_CASH = "CASH";

// Translated message helper (see buy-form for rationale).
type MsgFn = TFunction | undefined;
const msg = (t: MsgFn, key: string, en: string) => (t ? t(key) : en);

// Zod schema factory for DividendForm validation. `t` optional so the exported
// static schema keeps English messages (used by tests and type inference).
export const createDividendFormSchema = (t?: TFunction) =>
  z
    .object({
      accountId: z.string().min(1, {
        message: msg(t, "activity:form.err_select_account", "Please select an account."),
      }),
      symbol: z
        .string()
        .min(1, { message: msg(t, "activity:form.err_enter_symbol", "Please enter a symbol.") }),
      existingAssetId: z.string().nullable().optional(),
      exchangeMic: z.string().nullable().optional(),
      activityDate: z.date({
        error: requiredError(msg(t, "activity:form.err_select_date", "Please select a date.")),
      }),
      amount: z.coerce
        .number({
          error: invalidTypeError(
            msg(t, "activity:form.err_amount_number", "Amount must be a number."),
          ),
        })
        .min(0, {
          message: msg(t, "activity:form.err_amount_non_negative", "Amount must be non-negative."),
        }),
      // A cash dividend's amount before tax: input only, never saved.
      grossAmount: z.coerce.number().optional(),
      tax: z.coerce
        .number({
          error: invalidTypeError(
            msg(t, "activity:form.err_withholding_tax_number", "Withholding tax must be a number."),
          ),
        })
        .min(0, {
          message: msg(
            t,
            "activity:form.err_withholding_tax_non_negative",
            "Withholding tax must be non-negative.",
          ),
        })
        .default(0),
      comment: z.string().optional().nullable(),
      description: z.string().optional(),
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
      subtype: z.string().optional().nullable(),
      // Positivity for unitPrice/quantity is enforced in superRefine, only for
      // asset-backed subtypes: cash records persist 0 for these hidden fields,
      // and a top-level .positive() would reject editing them.
      unitPrice: z.coerce
        .number({
          error: invalidTypeError(
            msg(t, "activity:form.err_fmv_number", "FMV per unit must be a number."),
          ),
        })
        .optional(),
      quantity: z.coerce
        .number({
          error: invalidTypeError(
            msg(
              t,
              "activity:form.err_received_quantity_number",
              "Received quantity must be a number.",
            ),
          ),
        })
        .optional(),
      symbolQuoteCcy: z.string().nullable().optional(),
      symbolInstrumentType: z.string().nullable().optional(),
      assetMetadata: assetMetadataSchema,
      // Fee and tax lines (metadata.charges)
      ...createChargeLineFields(t),
    })
    .superRefine(createChargeLinesRefinement(t))
    .superRefine((data, ctx) => {
      if (data.grossAmount !== undefined && (data.tax ?? 0) > data.grossAmount) {
        ctx.addIssue({
          code: z.ZodIssueCode.custom,
          path: ["tax"],
          message: msg(
            t,
            "activity:form.err_charges_exceed_amount_before_tax",
            "Tax and fees can't be more than the amount before tax.",
          ),
        });
      }

      const isAssetBacked =
        data.subtype === ACTIVITY_SUBTYPES.DRIP ||
        data.subtype === ACTIVITY_SUBTYPES.DIVIDEND_IN_KIND;
      if (!isAssetBacked) return;

      if (!data.quantity) {
        ctx.addIssue({
          code: z.ZodIssueCode.custom,
          path: ["quantity"],
          message: msg(
            t,
            "activity:form.err_received_quantity_required",
            "Received quantity is required.",
          ),
        });
      } else if (data.quantity < 0) {
        ctx.addIssue({
          code: z.ZodIssueCode.custom,
          path: ["quantity"],
          message: msg(
            t,
            "activity:form.err_received_quantity_gt_zero",
            "Received quantity must be greater than 0.",
          ),
        });
      }
      if (!data.unitPrice) {
        if (data.amount) return;
        ctx.addIssue({
          code: z.ZodIssueCode.custom,
          path: ["unitPrice"],
          message: msg(
            t,
            "activity:form.err_enter_dividend_or_fmv",
            "Enter either dividend amount or FMV per unit.",
          ),
        });
      } else if (data.unitPrice < 0) {
        ctx.addIssue({
          code: z.ZodIssueCode.custom,
          path: ["unitPrice"],
          message: msg(t, "activity:form.err_fmv_gt_zero", "FMV per unit must be greater than 0."),
        });
      }
    });

// Zod schema for DividendForm validation (English messages; used by tests).
export const dividendFormSchema = createDividendFormSchema();

export type DividendFormValues = z.infer<typeof dividendFormSchema>;

interface DividendFormProps {
  accounts: AccountSelectOption[];
  defaultValues?: Partial<DividendFormValues>;
  onSubmit: (data: DividendFormValues) => void | Promise<void>;
  onCancel?: () => void;
  isLoading?: boolean;
  isEditing?: boolean;
  /** Whether to show manual symbol input instead of search */
  isManualSymbol?: boolean;
  /** Asset currency (from selected symbol) for advanced options */
  assetCurrency?: string;
  disclosureAssetCurrency?: string | null;
}

export function DividendForm({
  accounts,
  defaultValues,
  onSubmit,
  onCancel,
  isLoading = false,
  isEditing = false,
  isManualSymbol = false,
  assetCurrency,
  disclosureAssetCurrency,
}: DividendFormProps) {
  const { t } = useTranslation(["activity"]);
  const { data: settings } = useSettings();
  const baseCurrency = settings?.baseCurrency;

  const schema = useMemo(() => createDividendFormSchema(t), [t]);
  const fmvHelpText = t("activity:form.help_fmv_per_unit");

  // Compute initial account and currency for defaultValues
  const initialAccountId =
    defaultValues?.accountId ?? (accounts.length === 1 ? accounts[0].value : "");
  const initialAccount = accounts.find((a) => a.value === initialAccountId);
  const initialCurrency =
    defaultValues?.currency?.trim() || assetCurrency?.trim() || initialAccount?.currency;

  const form = useForm<DividendFormValues>({
    resolver: zodResolver(schema) as Resolver<DividendFormValues>,
    mode: "onSubmit", // Validate only on submit - works correctly with default values
    defaultValues: {
      accountId: initialAccountId,
      symbol: "",
      activityDate: new Date(),
      amount: undefined,
      tax: undefined,
      comment: null,
      fxRate: undefined,
      subtype: null,
      ...defaultValues,
      currency: defaultValues?.currency?.trim() || initialCurrency,
    },
  });

  useActivityCurrency(form, accounts, { isEditing });

  const { watch } = form;
  const { getFieldState, getValues, setValue } = form;
  const accountId = watch("accountId");
  const currency = watch("currency");
  const symbolInstrumentType = watch("symbolInstrumentType");
  const subtype = watch("subtype");
  const quantity = watch("quantity");
  const unitPrice = watch("unitPrice");
  const amountWasEdited = useRef(false);
  const isAssetBacked =
    subtype === ACTIVITY_SUBTYPES.DRIP || subtype === ACTIVITY_SUBTYPES.DIVIDEND_IN_KIND;
  const dividendMode = subtype ?? INCOME_MODE_CASH;
  // A cash dividend (including a return of capital) is entered before tax.
  const incomeAmounts = useIncomeAmounts(form, { enabled: !isAssetBacked });

  useEffect(() => {
    if (!isAssetBacked) return;
    const q = Number(quantity);
    const p = Number(unitPrice);
    if (amountWasEdited.current) return;
    const computedAmount = calculateIncomeFinalAmount({
      quantity,
      unitPrice,
      instrumentType: symbolInstrumentType,
      currency,
    });
    if (computedAmount === undefined) return;
    const currentAmount = Number(getValues("amount"));
    const quantityIsDirty = getFieldState("quantity").isDirty;
    const unitPriceIsDirty = getFieldState("unitPrice").isDirty;
    const shouldAutoSetAmount =
      quantityIsDirty ||
      unitPriceIsDirty ||
      !(Number.isFinite(currentAmount) && currentAmount >= 0);
    if (q > 0 && p > 0 && shouldAutoSetAmount) {
      if (currentAmount !== computedAmount) {
        setValue("amount", computedAmount, {
          shouldDirty: quantityIsDirty || unitPriceIsDirty,
          shouldValidate: false,
        });
      }
    }
  }, [
    currency,
    getFieldState,
    getValues,
    isAssetBacked,
    quantity,
    setValue,
    symbolInstrumentType,
    unitPrice,
  ]);

  const handleDividendModeChange = (value: string) => {
    setValue("subtype", value === INCOME_MODE_CASH ? null : value, {
      shouldDirty: true,
      shouldValidate: true,
    });
    if (value === INCOME_MODE_CASH || value === ACTIVITY_SUBTYPES.RETURN_OF_CAPITAL) {
      setValue("quantity", undefined, { shouldDirty: true, shouldValidate: false });
      setValue("unitPrice", undefined, { shouldDirty: true, shouldValidate: false });
    }
  };

  // Get account currency from selected account
  const selectedAccount = useMemo(
    () => accounts.find((a) => a.value === accountId),
    [accounts, accountId],
  );
  const accountCurrency = selectedAccount?.currency;
  const moneyDecimals = cryptoMoneyDecimals(selectedAccount?.accountType, symbolInstrumentType);

  const handleSubmit = createValidatedSubmit(form, async (data) => {
    await onSubmit(data);
  });

  return (
    <ActivityFormProvider {...form}>
      <form onSubmit={handleSubmit} className="space-y-4">
        <FormSection title={t("activity:form.section_asset_account")}>
          {/* Symbol Search/Input */}
          <SymbolSearch
            name="symbol"
            label={t("activity:form.label_asset")}
            isManualAsset={isManualSymbol}
            exchangeMicName="exchangeMic"
            currencyName="currency"
            quoteCcyName="symbolQuoteCcy"
            instrumentTypeName="symbolInstrumentType"
            existingAssetIdName="existingAssetId"
            assetMetadataName="assetMetadata"
          />
          <input type="hidden" {...form.register("assetMetadata.providerId")} />
          <input type="hidden" {...form.register("assetMetadata.providerSymbol")} />
          <input type="hidden" {...form.register("symbolQuoteCcy")} />
          <input type="hidden" {...form.register("symbolInstrumentType")} />
          <input type="hidden" {...form.register("existingAssetId")} />

          <AccountSelect name="accountId" accounts={accounts} />
          <DatePicker name="activityDate" label={t("activity:field_date")} />
        </FormSection>

        <FormSection title={t("activity:form.section_dividend")}>
          <div className="space-y-2">
            <div className="text-sm font-medium">{t("activity:form.dividend_type")}</div>
            <RadioGroup
              value={dividendMode}
              onValueChange={handleDividendModeChange}
              className="flex flex-wrap gap-4"
            >
              <div className="flex items-center space-x-2">
                <RadioGroupItem value={INCOME_MODE_CASH} id="dividend-type-cash" />
                <Label htmlFor="dividend-type-cash" className="cursor-pointer text-sm font-normal">
                  {t("activity:form.type_cash")}
                </Label>
              </div>
              <div className="flex items-center space-x-2">
                <RadioGroupItem value={ACTIVITY_SUBTYPES.DRIP} id="dividend-type-drip" />
                <Label htmlFor="dividend-type-drip" className="cursor-pointer text-sm font-normal">
                  {t("activity:form.type_drip")}
                </Label>
              </div>
              <div className="flex items-center space-x-2">
                <RadioGroupItem
                  value={ACTIVITY_SUBTYPES.DIVIDEND_IN_KIND}
                  id="dividend-type-in-kind"
                />
                <Label
                  htmlFor="dividend-type-in-kind"
                  className="cursor-pointer text-sm font-normal"
                >
                  {t("activity:form.type_in_kind")}
                </Label>
              </div>
              <div className="flex items-center space-x-2">
                <RadioGroupItem
                  value={ACTIVITY_SUBTYPES.RETURN_OF_CAPITAL}
                  id="dividend-type-return-of-capital"
                />
                <Label
                  htmlFor="dividend-type-return-of-capital"
                  className="cursor-pointer text-sm font-normal"
                >
                  {t("activity:form.type_return_of_capital")}
                </Label>
              </div>
            </RadioGroup>
          </div>

          {isAssetBacked && (
            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <QuantityInput
                name="quantity"
                data-testid="received-quantity-input"
                label={
                  subtype === ACTIVITY_SUBTYPES.DRIP
                    ? t("activity:form.label_reinvested_quantity")
                    : t("activity:form.label_received_quantity")
                }
              />
              <AmountInput
                name="unitPrice"
                data-testid="fmv-per-unit-input"
                label={
                  subtype === ACTIVITY_SUBTYPES.DRIP
                    ? t("activity:form.label_reinvestment_price")
                    : t("activity:form.label_fmv_per_unit")
                }
                labelHelpText={subtype === ACTIVITY_SUBTYPES.DRIP ? undefined : fmvHelpText}
                maxDecimalPlaces={DECIMAL_PRECISION}
                currency={currency}
              />
            </div>
          )}

          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            {isAssetBacked ? (
              <AmountInput
                name="amount"
                data-testid="dividend-amount-input"
                label={t("activity:form.label_dividend_amount")}
                currency={currency}
                onValueChange={() => {
                  amountWasEdited.current = true;
                }}
                maxDecimalPlaces={moneyDecimals}
              />
            ) : (
              <AmountInput
                name="grossAmount"
                label={t("activity:form.label_amount_before_tax")}
                currency={currency}
                onValueChange={incomeAmounts.onGrossAmountChange}
                maxDecimalPlaces={moneyDecimals}
              />
            )}
            <ChargeLinesField
              totalName="tax"
              linesName="taxLines"
              category="tax"
              label={t("activity:form.label_withholding_tax")}
              currency={currency}
              onValueChange={incomeAmounts.onChargeChange}
              onTotalChange={incomeAmounts.onChargeChange}
              maxDecimalPlaces={moneyDecimals}
            />
            {!isAssetBacked && (
              <AmountInput
                name="amount"
                label={t("activity:form.received_amount")}
                labelHelpText={t("activity:form.help_total_credit")}
                currency={currency}
                onValueChange={(value) => {
                  amountWasEdited.current = true;
                  incomeAmounts.onReceivedAmountChange(value);
                }}
                maxDecimalPlaces={moneyDecimals}
              />
            )}
          </div>
        </FormSection>

        {/* Advanced options (currency, FX rate) and notes, collapsed by default */}
        <AdvancedOptionsSection
          title={t("activity:form.section_advanced_notes")}
          dashed
          isEditing={isEditing}
          currencyName="currency"
          fxRateName="fxRate"
          activityType={ActivityType.DIVIDEND}
          assetCurrency={assetCurrency}
          disclosureAssetCurrency={disclosureAssetCurrency}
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
            {isEditing ? t("activity:form.button_update") : t("activity:form.button_add_dividend")}
          </Button>
        </div>
      </form>
    </ActivityFormProvider>
  );
}
