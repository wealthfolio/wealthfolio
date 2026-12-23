import {
  presentHoldingPerformance,
  getBaseHoldingPerformancePercent,
  type HoldingPerformanceMode,
} from "@/lib/holding-performance";
import type { ExchangeRate, Holding, MonetaryValue } from "@/lib/types";

export interface DisplayRate {
  currency: string;
  factor: number;
}

type Rate = Pick<ExchangeRate, "fromCurrency" | "toCurrency"> & {
  rate: number | string;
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
    const rate = Number(entry.rate);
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

export function holdingDisplay(holding: Holding, selected?: DisplayRate) {
  const code = selected?.currency.toUpperCase();
  const native = !code || code === holding.localCurrency.toUpperCase();
  const basis = native ? "local" : "base";
  const rate = native || code === holding.baseCurrency.toUpperCase() ? undefined : selected;
  return {
    currency: native ? holding.localCurrency : code,
    amount(value?: MonetaryValue | null) {
      return convert(value?.[basis], rate) ?? undefined;
    },
    performance(mode: HoldingPerformanceMode) {
      const result = presentHoldingPerformance(holding, mode, basis);
      return { ...result, amount: convert(result.amount, rate) ?? undefined };
    },
    realizedPercent: () =>
      native ? holding.realizedGainPct : getBaseHoldingPerformancePercent(holding, "realizedGain"),
  };
}

export function sortAmount(
  holding: Holding,
  value: MonetaryValue | null | undefined,
  selected?: DisplayRate,
) {
  return (selected ? holdingDisplay(holding, selected).amount(value) : value?.base) ?? undefined;
}

export function sortPerformanceAmount(
  holding: Holding,
  mode: HoldingPerformanceMode,
  selected?: DisplayRate,
) {
  return (
    (selected
      ? holdingDisplay(holding, selected).performance(mode).amount
      : presentHoldingPerformance(holding, mode, "base").amount) ?? undefined
  );
}

export function convert(value: number | null | undefined, display?: DisplayRate) {
  return value == null ? null : value * (display?.factor ?? 1);
}
