import { resolveSymbolQuote } from "@/adapters";
import TickerSearchInput from "@/components/ticker-search";
import {
  buildOccSymbol,
  formatOptionSubtitle,
  isValidOptionExpiration,
  parseOccSymbol,
} from "@/lib/occ-symbol";
import type { SymbolSearchResult } from "@/lib/types";
import { cn, formatDateISO, normalizeCurrency } from "@/lib/utils";
import {
  DatePickerInput,
  FormControl,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
  MoneyInput,
  useAmountFormatting,
  useDateFormatting,
} from "@wealthfolio/ui";
import { motion } from "motion/react";
import { useEffect, useId, useRef, useState, type RefObject } from "react";
import { useFormContext, type FieldPath, type FieldValues } from "react-hook-form";
import { useTranslation } from "react-i18next";

export type OptionPremiumState = undefined | "edited" | { contract: string };

export interface OptionCurrencyConfirmation {
  needsConfirmation: boolean;
  provisionalCurrency?: string;
  confirmed?: boolean;
}

interface OptionContractFieldsProps<TFieldValues extends FieldValues = FieldValues> {
  underlyingName: FieldPath<TFieldValues>;
  strikePriceName: FieldPath<TFieldValues>;
  expirationDateName: FieldPath<TFieldValues>;
  optionTypeName: FieldPath<TFieldValues>;
  /** Field name for currency — set from underlying ticker search result */
  currencyName?: FieldPath<TFieldValues>;
  /** Field name for exchangeMic — set from underlying ticker search result */
  exchangeMicName?: FieldPath<TFieldValues>;
  /** Field name for symbol quote currency hint — confirmed via resolveSymbolQuote */
  quoteCcyName?: FieldPath<TFieldValues>;
  /** Field name for unit price — pre-filled with option premium from provider */
  unitPriceName?: FieldPath<TFieldValues>;
  premiumMarker: RefObject<OptionPremiumState>;
  currencyConfirmation?: RefObject<OptionCurrencyConfirmation>;
}

export function OptionContractFields<TFieldValues extends FieldValues = FieldValues>({
  underlyingName,
  strikePriceName,
  expirationDateName,
  optionTypeName,
  currencyName,
  exchangeMicName,
  quoteCcyName,
  unitPriceName,
  premiumMarker,
  currencyConfirmation,
}: OptionContractFieldsProps<TFieldValues>) {
  const amountFormatting = useAmountFormatting();
  const dateFormatting = useDateFormatting();

  const { t } = useTranslation(["activity"]);
  const { control, setValue, getValues, watch } = useFormContext<TFieldValues>();
  const optionTypeId = useId();
  const [isExpirationFocused, setIsExpirationFocused] = useState(false);
  const [currencyOverwrites, setCurrencyOverwrites] = useState(0);
  const lookupPending = useRef(false);
  const localCurrencyConfirmation = useRef<OptionCurrencyConfirmation>({
    needsConfirmation: false,
  });
  const activeCurrencyConfirmation = currencyConfirmation ?? localCurrencyConfirmation;

  // Watch contract fields for summary display and OCC resolve
  const underlying = watch(underlyingName) as string | undefined;
  const strikePrice = watch(strikePriceName) as number | undefined;
  const expirationDate = watch(expirationDateName) as string | undefined;
  const optionType = watch(optionTypeName) as string | undefined;
  const exchangeMic = exchangeMicName ? (watch(exchangeMicName) as string | undefined) : undefined;
  const quoteCcy = quoteCcyName ? (watch(quoteCcyName) as string | undefined) : undefined;
  const currency = currencyName ? (watch(currencyName) as string | undefined) : undefined;

  // Summary in the saved subtitle's format ("Mar 29 $150.00 CALL"). The strike is in
  // the quote-currency hint the forms submit, which falls back to the activity currency.
  const contractSummary =
    strikePrice &&
    isValidOptionExpiration(expirationDate) &&
    (optionType === "CALL" || optionType === "PUT")
      ? formatOptionSubtitle(
          { underlying: underlying ?? "", expiration: expirationDate, optionType, strikePrice },
          quoteCcy || currency || "",
          { ...amountFormatting, ...dateFormatting },
        )
      : undefined;

  const handleUnderlyingSelect = (symbol: string, searchResult?: SymbolSearchResult) => {
    const upper = symbol.toUpperCase();

    // Try to parse as OCC symbol — either from user paste or option search result
    const parsed = parseOccSymbol(upper);
    const underlyingChanged =
      (getValues(underlyingName) as string | undefined)?.toUpperCase() !==
      (parsed?.underlying ?? upper);
    if (parsed) {
      // oxlint-disable-next-line typescript/no-explicit-any
      setValue(underlyingName, parsed.underlying as any, {
        shouldValidate: true,
        shouldDirty: true,
      });
      // oxlint-disable-next-line typescript/no-explicit-any
      setValue(strikePriceName, parsed.strikePrice as any, { shouldDirty: true });
      // oxlint-disable-next-line typescript/no-explicit-any
      setValue(expirationDateName, parsed.expiration as any, { shouldDirty: true });
      // oxlint-disable-next-line typescript/no-explicit-any
      setValue(optionTypeName, parsed.optionType as any, { shouldDirty: true });
    } else {
      // oxlint-disable-next-line typescript/no-explicit-any
      setValue(underlyingName, upper as any, { shouldValidate: true, shouldDirty: true });
    }

    if (searchResult?.currency && currencyName) {
      // oxlint-disable-next-line typescript/no-explicit-any
      setValue(currencyName, normalizeCurrency(searchResult.currency) as any);
    }
    if (searchResult?.exchangeMic && exchangeMicName) {
      // oxlint-disable-next-line typescript/no-explicit-any
      setValue(exchangeMicName, searchResult.exchangeMic as any);
    }

    // Replace the quote currency when supplied or when the underlying changes.
    const searchCurrency = searchResult?.currency?.trim();
    // Overwriting the quote currency needs a new lookup, unless one is already running. A changed
    // contract or exchange restarts it anyway.
    if (
      quoteCcyName &&
      searchCurrency &&
      getValues(quoteCcyName) !== searchCurrency &&
      !lookupPending.current
    ) {
      setCurrencyOverwrites((count) => count + 1);
    }
    if (quoteCcyName && (searchCurrency || underlyingChanged)) {
      // oxlint-disable-next-line typescript/no-explicit-any
      setValue(quoteCcyName, (searchCurrency || undefined) as any);
    }

    // Track whether currency needs provider confirmation (used by OCC resolve effect)
    activeCurrencyConfirmation.current = {
      needsConfirmation:
        !!currencyName &&
        !!searchResult &&
        searchResult.currencySource === "exchange_inferred" &&
        !searchResult.isExisting,
      provisionalCurrency: searchCurrency,
    };
  };

  // Resolve option contract quote when all contract fields are filled.
  // Builds OCC symbol → resolves via provider → sets currency + pre-fills premium.
  useEffect(() => {
    let cancelled = false;
    const contractKey =
      underlying &&
      strikePrice &&
      isValidOptionExpiration(expirationDate) &&
      (optionType === "CALL" || optionType === "PUT")
        ? buildOccSymbol(underlying, expirationDate, optionType, strikePrice)
        : undefined;
    const marker = premiumMarker.current;
    if (
      unitPriceName &&
      contractKey &&
      marker &&
      marker !== "edited" &&
      marker.contract !== contractKey
    ) {
      premiumMarker.current = undefined;
      // oxlint-disable-next-line typescript/no-explicit-any
      setValue(unitPriceName, undefined as any, { shouldDirty: true });
    }

    if (isExpirationFocused || !contractKey) return;

    lookupPending.current = true;
    resolveSymbolQuote(contractKey, exchangeMic, "OPTION")
      .then((resolved) => {
        if (
          cancelled ||
          getValues(underlyingName) !== underlying ||
          getValues(strikePriceName) !== strikePrice ||
          getValues(expirationDateName) !== expirationDate ||
          getValues(optionTypeName) !== optionType ||
          (exchangeMicName && getValues(exchangeMicName) !== exchangeMic)
        )
          return;

        const confirmedCurrency = resolved?.currency?.trim();
        if (confirmedCurrency && quoteCcyName) {
          // oxlint-disable-next-line typescript/no-explicit-any
          setValue(quoteCcyName, confirmedCurrency as any);
        }

        // Update activity currency if it was exchange-inferred and user hasn't changed it
        if (confirmedCurrency && activeCurrencyConfirmation.current.needsConfirmation) {
          activeCurrencyConfirmation.current.confirmed = true;
          if (
            currencyName &&
            getValues(currencyName) === activeCurrencyConfirmation.current.provisionalCurrency
          ) {
            // oxlint-disable-next-line typescript/no-explicit-any
            setValue(currencyName, confirmedCurrency as any, {
              shouldDirty: true,
              shouldValidate: true,
            });
          }
        }

        // Pre-fill premium if not already set by user
        if (resolved?.price != null && unitPriceName && premiumMarker.current !== "edited") {
          const currentPrice = getValues(unitPriceName);
          if (!currentPrice) {
            // oxlint-disable-next-line typescript/no-explicit-any
            setValue(unitPriceName, resolved.price as any, { shouldDirty: true });
            premiumMarker.current = { contract: contractKey };
          }
        }
      })
      .catch(() => {
        // Ignore — provisional currency from search result is already set
      })
      .finally(() => {
        if (!cancelled) lookupPending.current = false;
      });

    return () => {
      cancelled = true;
      lookupPending.current = false;
    };
    // oxlint-disable-next-line react/exhaustive-deps
  }, [
    underlying,
    strikePrice,
    expirationDate,
    optionType,
    exchangeMic,
    isExpirationFocused,
    currencyOverwrites,
  ]);

  return (
    <div className="space-y-4">
      <h4 className="text-muted-foreground text-sm font-medium">
        {t("activity:form.option_contract")}
      </h4>

      {/* Symbol search — accepts option contracts, underlying tickers, or OCC symbols */}
      <FormField
        control={control}
        name={underlyingName}
        render={({ field }) => (
          <FormItem className="-mt-2">
            <FormLabel>{t("activity:form.label_symbol")}</FormLabel>
            <FormControl>
              <TickerSearchInput
                onSelectResult={handleUnderlyingSelect}
                value={field.value as string}
                placeholder={t("activity:form.placeholder_search_option_ticker")}
              />
            </FormControl>
            <FormMessage className="text-xs" />
            {!field.value && (
              <p className="text-muted-foreground text-xs">
                {t("activity:form.contract_search_hint")}
              </p>
            )}
          </FormItem>
        )}
      />

      {/* Call / Put — segmented control matching the Stock/Option/Bond tabs */}
      <FormField
        control={control}
        name={optionTypeName}
        render={({ field }) => {
          const optionTypes = [
            {
              value: "CALL",
              label: t("activity:form.option_call"),
              iconPath: "M2 12L6 6L10 9L14 3",
            },
            {
              value: "PUT",
              label: t("activity:form.option_put"),
              iconPath: "M2 4L6 10L10 7L14 13",
            },
          ] as const;
          return (
            <FormItem>
              <FormControl>
                <div className="bg-muted relative flex items-center gap-1 rounded-lg p-1">
                  {optionTypes.map((option) => {
                    const isSelected = field.value === option.value;
                    return (
                      <button
                        key={option.value}
                        type="button"
                        onClick={() => field.onChange(option.value)}
                        className={cn(
                          "relative z-10 flex flex-1 cursor-pointer select-none items-center justify-center gap-2 rounded-md px-4 py-2 text-sm font-medium transition-colors",
                          "focus-visible:ring-ring focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-offset-2",
                          isSelected
                            ? "text-foreground"
                            : "text-muted-foreground hover:text-foreground",
                        )}
                      >
                        {isSelected && (
                          <motion.div
                            layoutId={`option-type-indicator-${optionTypeId}`}
                            data-slot="segmented-thumb"
                            className="absolute inset-0 -z-10 rounded-md bg-(--segmented-thumb) bg-(image:--segmented-thumb-image) shadow-(--segmented-thumb-shadow)"
                            initial={false}
                            transition={{ type: "spring", stiffness: 400, damping: 30 }}
                          />
                        )}
                        <svg
                          width="16"
                          height="16"
                          viewBox="0 0 16 16"
                          fill="none"
                          className="shrink-0"
                        >
                          <path
                            d={option.iconPath}
                            stroke="currentColor"
                            strokeWidth="2"
                            strokeLinecap="round"
                            strokeLinejoin="round"
                          />
                        </svg>
                        <span>{option.label}</span>
                      </button>
                    );
                  })}
                </div>
              </FormControl>
              <FormMessage />
            </FormItem>
          );
        }}
      />

      {/* Strike Price + Expiration Date */}
      <div className="grid grid-cols-2 gap-4">
        <FormField
          control={control}
          name={strikePriceName}
          render={({ field }) => (
            <FormItem>
              <FormLabel>{t("activity:form.strike_price")}</FormLabel>
              <FormControl>
                <MoneyInput
                  {...field}
                  value={field.value as number | undefined}
                  maxDecimalPlaces={3}
                  className="h-10"
                  aria-label={t("activity:form.strike_price")}
                />
              </FormControl>
              <FormMessage />
            </FormItem>
          )}
        />
        <FormField
          control={control}
          name={expirationDateName}
          render={({ field }) => (
            <FormItem>
              <FormLabel>{t("activity:form.expiration")}</FormLabel>
              <FormControl>
                <DatePickerInput
                  onChange={(date) => field.onChange(date ? formatDateISO(date) : "")}
                  onBlur={field.onBlur}
                  onFocusChange={setIsExpirationFocused}
                  value={field.value as string | undefined}
                  disabled={field.disabled}
                />
              </FormControl>
              <FormMessage />
            </FormItem>
          )}
        />
      </div>

      {/* Contract Summary — confirms what the user is building */}
      {contractSummary && (
        <div className="bg-muted/50 border-border rounded-md border px-3 py-2">
          <span className="text-muted-foreground text-2xs font-medium tracking-wider uppercase">
            {t("activity:form.contract")}
          </span>
          <p className="text-sm font-medium tabular-nums">{contractSummary}</p>
        </div>
      )}
    </div>
  );
}
