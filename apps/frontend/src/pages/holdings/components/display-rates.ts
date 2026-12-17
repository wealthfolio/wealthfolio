import type { ExchangeRate, Holding } from "@/lib/types";

export interface DisplayRate {
  currency: string;
  factor: number;
}

type Rate = Pick<ExchangeRate, "fromCurrency" | "toCurrency" | "rate"> & {
  timestamp?: string | null;
};

function quoteTime(rate: Rate) {
  const time = Date.parse(rate.timestamp ?? "");
  return Number.isFinite(time) ? time : -Infinity;
}

export function displayRates(base: string | undefined, rates: Rate[]): DisplayRate[] {
  if (!base) return [];
  const baseCode = base.toUpperCase();
  const result = new Map([[baseCode, 1]]);
  const ordered = [...rates].sort((a, b) => {
    const first = quoteTime(a);
    const second = quoteTime(b);
    return first === second ? 0 : second - first;
  });
  for (const entry of ordered) {
    const fromCurrency = entry.fromCurrency.toUpperCase();
    const toCurrency = entry.toCurrency.toUpperCase();
    const rate = entry.rate;
    if (fromCurrency !== baseCode && toCurrency !== baseCode) continue;
    const direct = fromCurrency === baseCode;
    const currency = direct ? toCurrency : fromCurrency;
    const factor = direct ? rate : 1 / rate;
    if (Number.isFinite(factor) && factor > 0 && !result.has(currency)) {
      result.set(currency, factor);
    }
  }
  return Array.from(result, ([currency, factor]) => ({ currency, factor }));
}

// A native match must use the original cost and performance, even when a spot rate exists.
export function holdingRate(
  holding: Pick<Holding, "localCurrency" | "baseCurrency">,
  selected?: DisplayRate,
) {
  if (!selected || selected.currency.toUpperCase() === holding.localCurrency.toUpperCase())
    return undefined;
  if (selected.currency.toUpperCase() === holding.baseCurrency.toUpperCase())
    return { currency: selected.currency, factor: 1 };
  return selected;
}

export function convert(value: number | null | undefined, display?: DisplayRate) {
  return value == null ? null : value * (display?.factor ?? 1);
}
