import { shouldDisplayAnnualizedPerformanceReturn } from "@/lib/performance";
import type { Holding, PerformanceResult } from "@/lib/types";

const numberOrNull = (value: number | null | undefined): number | null =>
  value == null || !Number.isFinite(Number(value)) ? null : Number(value);

export interface MoneyWeightedReturnDisplay {
  value: number;
  annualized: boolean;
}

/**
 * Money-weighted return for a headline: the period figure for ranges under a
 * year, the annualized figure for longer ones (a multi-year total is hard to read).
 */
export function performanceMoneyWeightedReturn(
  result: PerformanceResult | null | undefined,
): MoneyWeightedReturnDisplay | null {
  if (!result) return null;
  if (shouldDisplayAnnualizedPerformanceReturn(result)) {
    const annualized = numberOrNull(result.returns?.moneyWeighted?.annualized);
    return annualized == null ? null : { value: annualized, annualized: true };
  }
  const period = numberOrNull(result.returns?.moneyWeighted?.period);
  return period == null ? null : { value: period, annualized: false };
}

/** A carried-forward close hasn't moved in the chart's session. Keep the
 * original quote and its last-session change intact in the holdings cache. */
export function holdingsForSession(holdings: Holding[], sessionDate?: string): Holding[] {
  if (!sessionDate) return holdings;
  return holdings.map((holding) => {
    const change = holding.dayChange;
    if (!change || !holding.asOfDate || holding.asOfDate >= sessionDate) return holding;
    return {
      ...holding,
      dayChange: {
        local: change.local == null ? null : 0,
        base: change.base == null ? null : 0,
      },
      dayChangePct: holding.dayChangePct == null ? null : 0,
    };
  });
}
