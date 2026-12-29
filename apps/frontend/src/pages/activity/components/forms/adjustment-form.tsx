import { useSettings } from "@/hooks/use-settings";
import {
  ACTIVITY_SUBTYPES,
  ActivityType,
  DECIMAL_PRECISION,
  InstrumentType,
  QuoteMode,
} from "@/lib/constants";
import { cryptoMoneyDecimals } from "@/lib/currency-decimals";
import { invalidTypeError, requiredError } from "@/lib/zod-errors";
import { zodResolver } from "@hookform/resolvers/zod";
import { AnimatedToggleGroup } from "@wealthfolio/ui/components/ui/animated-toggle-group";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import type { TFunction } from "i18next";
import { useMemo } from "react";
import { useForm, type Resolver } from "react-hook-form";
import { ActivityFormProvider } from "./fields/activity-form-provider";
import { useTranslation } from "react-i18next";
import { z } from "zod";
import { useActivityCurrency } from "../../hooks/use-activity-currency";
import {
  AccountSelect,
  AdvancedOptionsSection,
  AmountInput,
  createValidatedSubmit,
  DatePicker,
  FormSection,
  DescriptionInput,
  NotesInput,
  QuantityInput,
  SymbolSearch,
  type AccountSelectOption,
} from "./fields";
import { Spinner } from "@wealthfolio/ui";

export type AdjustmentMode = "cash" | "securities";

type MsgFn = TFunction | undefined;
const msg = (t: MsgFn, key: string, en: string) => (t ? t(key) : en);

const assetMetadataSchema = z
  .object({
    name: z.string().nullable().optional(),
    kind: z.string().nullable().optional(),
    exchangeMic: z.string().nullable().optional(),
    providerId: z.string().nullable().optional(),
    providerSymbol: z.string().nullable().optional(),
  })
  .optional();

export const createAdjustmentFormSchema = (t?: TFunction) =>
  z
    .object({
      adjustmentMode: z.enum(["cash", "securities"]).default("cash"),
      accountId: z.string().min(1, {
        message: msg(t, "activity:form.err_select_account", "Please select an account."),
      }),
      activityDate: z.date({
        error: requiredError(msg(t, "activity:form.err_select_date", "Please select a date.")),
      }),
      amount: z.coerce
        .number({
          error: invalidTypeError(
            msg(t, "activity:form.err_amount_number", "Amount must be a number."),
          ),
        })
        .nonnegative({
          message: msg(t, "activity:form.err_amount_non_negative", "Amount must be non-negative."),
        })
        .optional()
        .nullable(),
      assetId: z.string().optional().nullable(),
      existingAssetId: z.string().nullable().optional(),
      quantity: z.coerce
        .number({
          error: invalidTypeError(
            msg(t, "activity:form.err_quantity_number", "Quantity must be a number."),
          ),
        })
        .nonnegative()
        .optional()
        .nullable(),
      unitPrice: z.coerce
        .number({
          error: invalidTypeError(
            msg(t, "activity:form.err_price_number", "Price must be a number."),
          ),
        })
        .nonnegative()
        .optional()
        .nullable(),
      comment: z.string().optional().nullable(),
      description: z.string().optional(),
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
      quoteMode: z.enum([QuoteMode.MARKET, QuoteMode.MANUAL]).default(QuoteMode.MARKET),
      exchangeMic: z.string().nullable().optional(),
      symbolQuoteCcy: z.string().nullable().optional(),
      symbolInstrumentType: z.string().nullable().optional(),
      assetMetadata: assetMetadataSchema,
    })
    .superRefine((data, ctx) => {
      if (data.adjustmentMode === "securities" && !data.assetId?.trim()) {
        ctx.addIssue({
          code: z.ZodIssueCode.custom,
          path: ["assetId"],
          message: msg(t, "activity:form.err_select_symbol", "Please select a symbol."),
        });
      }

      if (isCostBasisAdjustment(data.subtype)) {
        if (data.adjustmentMode !== "securities") {
          ctx.addIssue({
            code: z.ZodIssueCode.custom,
            path: ["assetId"],
            message: msg(t, "activity:form.err_select_symbol", "Please select a symbol."),
          });
        }
        if (!(data.amount != null && data.amount > 0)) {
          ctx.addIssue({
            code: z.ZodIssueCode.custom,
            path: ["amount"],
            message: msg(t, "activity:form.err_enter_amount", "Please enter an amount."),
          });
        }
      }

      if (data.subtype?.trim().toUpperCase() === ACTIVITY_SUBTYPES.OPTION_EXPIRY) {
        if (data.adjustmentMode !== "securities") {
          ctx.addIssue({
            code: z.ZodIssueCode.custom,
            path: ["assetId"],
            message: msg(t, "activity:form.err_select_symbol", "Please select a symbol."),
          });
        }
        if (
          data.symbolInstrumentType?.trim() &&
          data.symbolInstrumentType.trim().toUpperCase() !== InstrumentType.OPTION
        ) {
          ctx.addIssue({
            code: z.ZodIssueCode.custom,
            path: ["assetId"],
            message: msg(
              t,
              "activity:form.err_option_contract_required",
              "Choose the option contract that expired, not its underlying stock.",
            ),
          });
        }
        if (!(data.quantity != null && data.quantity > 0)) {
          ctx.addIssue({
            code: z.ZodIssueCode.custom,
            path: ["quantity"],
            message: msg(t, "activity:form.err_enter_quantity", "Please enter a quantity."),
          });
        }
      }
    });

/** RETURN_OF_CAPITAL / NOTIONAL_DISTRIBUTION: move an asset's cost basis by the amount. */
function isCostBasisAdjustment(subtype: string | null | undefined): boolean {
  const normalized = subtype?.trim().toUpperCase();
  return (
    normalized === ACTIVITY_SUBTYPES.RETURN_OF_CAPITAL ||
    normalized === ACTIVITY_SUBTYPES.NOTIONAL_DISTRIBUTION
  );
}

export const adjustmentFormSchema = createAdjustmentFormSchema();

export type AdjustmentFormValues = z.infer<typeof adjustmentFormSchema>;

interface AdjustmentFormProps {
  accounts: AccountSelectOption[];
  defaultValues?: Partial<AdjustmentFormValues>;
  onSubmit: (data: AdjustmentFormValues) => void | Promise<void>;
  onCancel?: () => void;
  isLoading?: boolean;
  isEditing?: boolean;
  disclosureAssetCurrency?: string | null;
}

export function AdjustmentForm({
  accounts,
  defaultValues,
  onSubmit,
  onCancel,
  isLoading = false,
  isEditing = false,
  disclosureAssetCurrency,
}: AdjustmentFormProps) {
  const { t } = useTranslation(["activity"]);
  const { data: settings } = useSettings();
  const baseCurrency = settings?.baseCurrency;
  const schema = useMemo(() => createAdjustmentFormSchema(t), [t]);

  const initialAccountId =
    defaultValues?.accountId ?? (accounts.length === 1 ? accounts[0].value : "");
  const initialAccount = accounts.find((account) => account.value === initialAccountId);
  const initialCurrency = defaultValues?.currency?.trim() || initialAccount?.currency;

  const form = useForm<AdjustmentFormValues>({
    resolver: zodResolver(schema) as Resolver<AdjustmentFormValues>,
    mode: "onSubmit",
    defaultValues: {
      adjustmentMode: "cash",
      accountId: initialAccountId,
      activityDate: new Date(),
      amount: null,
      assetId: null,
      quantity: null,
      unitPrice: null,
      comment: null,
      fxRate: undefined,
      subtype: null,
      quoteMode: QuoteMode.MARKET,
      ...defaultValues,
      currency: defaultValues?.currency?.trim() || initialCurrency,
    },
  });

  useActivityCurrency(form, accounts, { isEditing });

  const adjustmentMode = form.watch("adjustmentMode");
  const accountId = form.watch("accountId");
  const currency = form.watch("currency");
  const subtype = form.watch("subtype");
  const symbolInstrumentType = form.watch("symbolInstrumentType");
  const selectedAccount = useMemo(
    () => accounts.find((account) => account.value === accountId),
    [accounts, accountId],
  );
  const accountCurrency = selectedAccount?.currency;
  const moneyDecimals = cryptoMoneyDecimals(selectedAccount?.accountType, symbolInstrumentType);
  const isCashMode = adjustmentMode === "cash";
  const subtypeOptions = useMemo(() => {
    const currentSubtype = subtype?.trim();
    const isCurrentOptionExpiry = currentSubtype?.toUpperCase() === ACTIVITY_SUBTYPES.OPTION_EXPIRY;
    const canSelectOptionExpiry =
      symbolInstrumentType?.trim().toUpperCase() === InstrumentType.OPTION || isCurrentOptionExpiry;
    const options: string[] = canSelectOptionExpiry
      ? [isCurrentOptionExpiry && currentSubtype ? currentSubtype : ACTIVITY_SUBTYPES.OPTION_EXPIRY]
      : [ACTIVITY_SUBTYPES.RETURN_OF_CAPITAL, ACTIVITY_SUBTYPES.NOTIONAL_DISTRIBUTION];
    if (currentSubtype && !options.includes(currentSubtype)) {
      return [currentSubtype, ...options];
    }
    return options;
  }, [subtype, symbolInstrumentType]);

  const handleModeChange = (mode: AdjustmentMode) => {
    form.setValue("adjustmentMode", mode, { shouldValidate: false });
    if (mode === "cash") {
      form.setValue("assetId", null);
      form.setValue("existingAssetId", undefined);
      form.setValue("exchangeMic", undefined);
      form.setValue("symbolQuoteCcy", undefined);
      form.setValue("symbolInstrumentType", undefined);
      form.setValue("assetMetadata", undefined);
      form.setValue("quantity", null);
      form.setValue("unitPrice", null);
      if (
        subtype?.trim().toUpperCase() === ACTIVITY_SUBTYPES.OPTION_EXPIRY ||
        isCostBasisAdjustment(subtype)
      ) {
        form.setValue("subtype", null);
      }
    }
  };

  const handleSubmit = createValidatedSubmit(form, async (data) => {
    if (data.adjustmentMode === "securities" && !data.symbolQuoteCcy && data.currency) {
      data.symbolQuoteCcy = data.currency;
    }
    await onSubmit(data);
  });

  const modeItems = [
    { value: "cash" as const, label: t("activity:form.transfer_mode_cash") },
    { value: "securities" as const, label: t("activity:form.transfer_mode_securities") },
  ];

  return (
    <ActivityFormProvider {...form}>
      <form onSubmit={handleSubmit} className="space-y-4">
        <FormSection
          title={t("activity:type_adjustment")}
          action={
            <AnimatedToggleGroup
              items={modeItems}
              value={adjustmentMode}
              onValueChange={handleModeChange}
              size="sm"
              rounded="lg"
            />
          }
        >
          <AccountSelect name="accountId" accounts={accounts} />
          <DatePicker name="activityDate" label={t("activity:field_date")} />
        </FormSection>

        <FormSection
          title={
            isCashMode ? t("activity:form.section_amount") : t("activity:form.section_securities")
          }
        >
          {isCashMode ? (
            <AmountInput
              name="amount"
              label={t("activity:form.label_amount")}
              currency={currency}
              maxDecimalPlaces={moneyDecimals}
            />
          ) : (
            <>
              <SymbolSearch
                name="assetId"
                isManualAsset={form.watch("quoteMode") === QuoteMode.MANUAL}
                exchangeMicName="exchangeMic"
                quoteModeName="quoteMode"
                currencyName="currency"
                quoteCcyName="symbolQuoteCcy"
                instrumentTypeName="symbolInstrumentType"
                existingAssetIdName="existingAssetId"
                assetMetadataName="assetMetadata"
              />
              <input type="hidden" {...form.register("assetMetadata.name")} />
              <input type="hidden" {...form.register("assetMetadata.kind")} />
              <input type="hidden" {...form.register("symbolQuoteCcy")} />
              <input type="hidden" {...form.register("symbolInstrumentType")} />
              <input type="hidden" {...form.register("existingAssetId")} />
              <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                <QuantityInput name="quantity" label={t("activity:form.label_quantity")} />
                <AmountInput
                  name="unitPrice"
                  label={t("activity:form.label_price")}
                  currency={currency}
                  maxDecimalPlaces={DECIMAL_PRECISION}
                />
              </div>
              <AmountInput
                name="amount"
                label={t("activity:form.label_amount")}
                currency={currency}
                maxDecimalPlaces={moneyDecimals}
              />
            </>
          )}
        </FormSection>

        <AdvancedOptionsSection
          title={t("activity:form.section_advanced_notes")}
          dashed
          isEditing={isEditing}
          currencyName="currency"
          fxRateName="fxRate"
          subtypeName="subtype"
          activityType={ActivityType.ADJUSTMENT}
          subtypeOptions={subtypeOptions}
          disclosureAssetCurrency={disclosureAssetCurrency}
          accountCurrency={accountCurrency}
          baseCurrency={baseCurrency}
          showSubtype={!isCashMode}
        >
          <DescriptionInput />
          <NotesInput
            name="comment"
            label={t("activity:form.label_notes")}
            placeholder={t("activity:form.placeholder_note")}
          />
        </AdvancedOptionsSection>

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
              : t("activity:form.button_add_prefixed", { action: t("activity:type_adjustment") })}
          </Button>
        </div>
      </form>
    </ActivityFormProvider>
  );
}
