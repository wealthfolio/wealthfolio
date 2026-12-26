import { AccountType, DECIMAL_PRECISION, InstrumentType } from "@/lib/constants";
import { getQuoteUnitCurrency } from "@wealthfolio/ui/lib/currencies";

/** Display an existing amount without rounding away stored fractional digits. */
export function valueDecimalPlaces(value: number | string | null | undefined): number {
  const [coefficient, exponent = "0"] = String(value ?? 0)
    .toLowerCase()
    .split("e");
  return Math.max(0, (coefficient.split(".")[1]?.length ?? 0) - Number(exponent));
}

/**
 * Crypto quote currencies priced at 8 fraction digits. Keep in lockstep with
 * the crypto arm of `currency_fraction_digits` in
 * crates/core/src/fx/currency.rs (dollar-pegged stablecoins deliberately keep
 * the two-decimal fiat default there and here).
 */
const CRYPTO_QUOTE_CURRENCIES = new Set([
  "BTC",
  "ETH",
  "XRP",
  "LTC",
  "BCH",
  "ADA",
  "DOT",
  "LINK",
  "XLM",
  "DOGE",
  "UNI",
  "SOL",
  "AVAX",
  "MATIC",
  "ATOM",
  "ALGO",
  "VET",
  "FIL",
  "TRX",
  "ETC",
  "XMR",
  "AAVE",
  "MKR",
  "COMP",
  "SNX",
  "YFI",
  "SUSHI",
  "CRV",
]);

/**
 * Fraction digits of the currency's minor unit, for accounting: rounding a
 * calculated total, sizing amount inputs, judging tolerances. Keep in lockstep
 * with `currency_fraction_digits` in crates/core/src/fx/currency.rs, including
 * minor-unit aliases. This is not display precision: Intl/CLDR differs from
 * core for currencies such as HUF, IDR and IQD.
 */
export function currencyFractionDigits(currency: string | undefined): number {
  if (!currency) return 2;
  const upper = (getQuoteUnitCurrency(currency)?.major ?? currency).toUpperCase();
  if (CRYPTO_QUOTE_CURRENCIES.has(upper)) return 8;
  switch (upper) {
    case "BIF":
    case "CLP":
    case "DJF":
    case "GNF":
    case "ISK":
    case "JPY":
    case "KMF":
    case "KRW":
    case "PYG":
    case "RWF":
    case "UGX":
    case "UYI":
    case "VND":
    case "VUV":
    case "XAF":
    case "XOF":
    case "XPF":
      return 0;
    case "BHD":
    case "IQD":
    case "JOD":
    case "KWD":
    case "LYD":
    case "OMR":
    case "TND":
      return 3;
    case "CLF":
    case "UYW":
      return 4;
    default:
      return 2;
  }
}

/**
 * Decimal places of one minor unit in the currency's own units, for rounding
 * a calculated total. A minor-unit quote such as GBp (pence) is itself one
 * minor unit of its major currency, so it rounds to whole units. Mirrors
 * `currency_cash_scale` in activities_service.rs.
 */
export function currencyCashDigits(currency: string | undefined): number {
  return getQuoteUnitCurrency(currency) ? 0 : currencyFractionDigits(currency);
}

/** One minor unit of the currency. Mirrors `currency_minor_unit` in core. */
export function currencyMinorUnit(currency: string | undefined): number {
  return 10 ** -currencyFractionDigits(currency);
}

/**
 * Whether a cash amount is below zero once rounded to the currency's minor
 * unit. Replayed activities can leave a balance such as -0.00001 after a
 * crypto buy priced past the cent; it shows as zero, so it is not negative.
 * Mirrors `is_below_zero_in_currency` in crates/core/src/fx/currency.rs.
 */
export function isNegativeCashAmount(value: number, currency: string | undefined): boolean {
  const digits = currencyFractionDigits(currency);
  // Snap float error first: 100 - 100.005 is -0.0049999999999954, exactly -0.005 in core.
  // Keep at least 8 decimals, the precision of stored valuations, so -0.49999999 JPY stays as is.
  return Number(value.toFixed(Math.max(digits + 6, 8))) <= -(10 ** -digits) / 2;
}

/** Whether an instrument type names crypto ("CRYPTO", or a provider's "CRYPTOCURRENCY"). */
export function isCryptoInstrument(instrumentType: unknown): boolean {
  const normalizedType =
    typeof instrumentType === "string" ? instrumentType.trim().toUpperCase() : "";
  return normalizedType === InstrumentType.CRYPTO || normalizedType === "CRYPTOCURRENCY";
}

/**
 * Decimals a money field takes in a crypto account, or for a crypto asset's
 * trade or income: exchanges keep cash past the cent (Kraken keeps USD to 4
 * places, Binance USDT to 8). `undefined` otherwise, so the field follows its
 * currency.
 */
export function cryptoMoneyDecimals(
  accountType: string | undefined,
  instrumentType?: unknown,
): number | undefined {
  return accountType === AccountType.CRYPTOCURRENCY || isCryptoInstrument(instrumentType)
    ? DECIMAL_PRECISION
    : undefined;
}
