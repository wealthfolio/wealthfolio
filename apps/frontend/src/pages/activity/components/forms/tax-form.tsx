import { useSettings } from "@/hooks/use-settings";
import { ActivityType } from "@/lib/constants";
import { cryptoMoneyDecimals } from "@/lib/currency-decimals";
import { invalidTypeError, requiredError } from "@/lib/zod-errors";
import { zodResolver } from "@hookform/resolvers/zod";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { useMemo } from "react";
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
  createValidatedSubmit,
  DatePicker,
  FormSection,
  DescriptionInput,
  NotesInput,
  type AccountSelectOption,
} from "./fields";
import { Spinner } from "@wealthfolio/ui";

// Translated message helper (see buy-form for rationale).
type MsgFn = TFunction | undefined;
const msg = (t: MsgFn, key: string, en: string) => (t ? t(key) : en);

// Zod schema factory for TaxForm validation. `t` optional so the exported
// static schema keeps English messages (used by tests and type inference).
export const createTaxFormSchema = (t?: TFunction) =>
  z.object({
    accountId: z
      .string()
      .min(1, { message: msg(t, "activity:form.err_select_account", "Please select an account.") }),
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
    comment: z.string().optional().nullable(),
    description: z.string().optional(),
    // Advanced options
    currency: z
      .string({ error: msg(t, "activity:form.err_currency_required", "Currency is required.") })
      .min(1, { message: msg(t, "activity:form.err_currency_required", "Currency is required.") }),
    subtype: z.string().optional().nullable(),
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
  });

// Zod schema for TaxForm validation (English messages; used by tests).
export const taxFormSchema = createTaxFormSchema();

export type TaxFormValues = z.infer<typeof taxFormSchema>;

interface TaxFormProps {
  accounts: AccountSelectOption[];
  defaultValues?: Partial<TaxFormValues>;
  onSubmit: (data: TaxFormValues) => void | Promise<void>;
  onCancel?: () => void;
  isLoading?: boolean;
  isEditing?: boolean;
}

export function TaxForm({
  accounts,
  defaultValues,
  onSubmit,
  onCancel,
  isLoading = false,
  isEditing = false,
}: TaxFormProps) {
  const { t } = useTranslation(["activity"]);
  const { data: settings } = useSettings();
  const baseCurrency = settings?.baseCurrency;

  const schema = useMemo(() => createTaxFormSchema(t), [t]);

  // Compute initial account and currency for defaultValues
  const initialAccountId =
    defaultValues?.accountId ?? (accounts.length === 1 ? accounts[0].value : "");
  const initialAccount = accounts.find((a) => a.value === initialAccountId);
  const initialCurrency = defaultValues?.currency?.trim() || initialAccount?.currency;

  const form = useForm<TaxFormValues>({
    resolver: zodResolver(schema) as Resolver<TaxFormValues>,
    mode: "onSubmit", // Validate only on submit - works correctly with default values
    defaultValues: {
      accountId: initialAccountId,
      activityDate: new Date(),
      amount: undefined,
      comment: null,
      subtype: null,
      ...defaultValues,
      currency: defaultValues?.currency?.trim() || initialCurrency,
    },
  });

  useActivityCurrency(form, accounts, { isEditing });

  const { watch } = form;
  const accountId = watch("accountId");
  const currency = watch("currency");

  // Get account currency from selected account
  const selectedAccount = useMemo(
    () => accounts.find((a) => a.value === accountId),
    [accounts, accountId],
  );
  const accountCurrency = selectedAccount?.currency;
  const moneyDecimals = cryptoMoneyDecimals(selectedAccount?.accountType);

  const handleSubmit = createValidatedSubmit(form, async (data) => {
    // An untouched numeric default may be less precise than the stored decimal.
    // Currency changes explicitly mark rate resets dirty in useActivityCurrency.
    await onSubmit({
      ...data,
      fxRate: isEditing && !form.getFieldState("fxRate").isDirty ? undefined : data.fxRate,
    });
  });

  return (
    <ActivityFormProvider {...form}>
      <form onSubmit={handleSubmit} className="space-y-4">
        <FormSection title={t("activity:form.section_account")}>
          <AccountSelect name="accountId" accounts={accounts} />
          <DatePicker name="activityDate" label={t("activity:field_date")} />
        </FormSection>

        <FormSection title={t("activity:form.section_amount")}>
          <AmountInput
            name="amount"
            label={t("activity:form.label_amount")}
            currency={currency}
            maxDecimalPlaces={moneyDecimals}
          />
        </FormSection>

        {/* Advanced options (currency, FX rate, subtype) and notes, collapsed by default */}
        <AdvancedOptionsSection
          title={t("activity:form.section_advanced_notes")}
          dashed
          isEditing={isEditing}
          currencyName="currency"
          fxRateName="fxRate"
          subtypeName="subtype"
          activityType={ActivityType.TAX}
          accountCurrency={accountCurrency}
          baseCurrency={baseCurrency}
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
            {isEditing ? t("activity:form.button_update") : t("activity:form.button_add_tax")}
          </Button>
        </div>
      </form>
    </ActivityFormProvider>
  );
}
