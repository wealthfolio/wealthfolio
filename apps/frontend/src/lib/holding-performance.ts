import { HoldingType } from "./constants";
import type { Holding } from "@/lib/types";
import { subtractAmounts } from "./monetary-value";

export type HoldingPerformanceMetric =
  | "unrealizedGain"
  | "realizedGain"
  | "totalGain"
  | "totalReturn";

export type HoldingPerformanceMode = "daily" | "unrealized" | "pnl" | "return";

type HoldingPerformanceValues = Pick<
  Holding,
  | "costBasis"
  | "unrealizedGain"
  | "realizedGain"
  | "totalGain"
  | "totalReturn"
  | "returnBasis"
  | "grossCostBasis"
  | "grossReturnBasis"
>;

type HoldingPerformanceModeValues = HoldingPerformanceValues & Pick<Holding, "dayChangePct">;

function percentFromBasis(amount: number | null, basis: number | null): number | null {
  if (amount == null || basis == null) return null;
  const exposure = Math.abs(basis);
  if (exposure > 0) return amount / exposure;
  return amount === 0 ? 0 : null;
}

/** Average cost per unit on the same scale as the quote (quantity * price * multiplier = value). */
export function getAveragePrice(
  holding: Pick<Holding, "costBasis" | "quantity" | "contractMultiplier">,
): number | null {
  const costBasis = holding.costBasis?.local;
  const multiplier = holding.contractMultiplier ?? 1;
  const costUnits = multiplier > 0 ? holding.quantity * multiplier : holding.quantity;
  return costBasis == null || costUnits === 0 ? null : costBasis / costUnits;
}

/** Returns the FX-inclusive performance percentage for a base-currency amount. */
export function getBaseHoldingPerformancePercent(
  holding: HoldingPerformanceValues,
  metric: HoldingPerformanceMetric,
): number | null {
  // Each long or short side at its whole cost, so that they do not cancel.
  const cost = holding.grossCostBasis ?? holding.costBasis;
  const total = holding.grossReturnBasis ?? holding.returnBasis;
  if (metric === "unrealizedGain") {
    if (holding.unrealizedGain == null || cost == null) return null;
    return percentFromBasis(holding.unrealizedGain.base, cost.base);
  }

  if (metric === "realizedGain") {
    if (holding.realizedGain == null || total == null) return null;
    const disposedBasis = subtractAmounts(total.base, cost?.base);
    return percentFromBasis(holding.realizedGain.base, disposedBasis);
  }

  const amount = metric === "totalReturn" ? holding.totalReturn : holding.totalGain;
  if (amount == null || total == null) return null;
  return percentFromBasis(amount.base, total.base);
}

/** Selects the percentage matching base-currency values for a performance mode. */
export function getBaseHoldingPerformancePercentForMode(
  holding: HoldingPerformanceModeValues,
  mode: HoldingPerformanceMode,
): number | null {
  if (mode === "unrealized") {
    return getBaseHoldingPerformancePercent(holding, "unrealizedGain");
  }
  if (mode === "daily") return holding.dayChangePct ?? null;
  if (mode === "return") {
    return getBaseHoldingPerformancePercent(holding, "totalReturn");
  }
  return getBaseHoldingPerformancePercent(holding, "totalGain");
}

/** Select both figures from the same metric. An aggregate can have a known
 * open position but no complete sales history across its source accounts. */
export function presentHoldingPerformance(
  holding: Holding,
  mode: HoldingPerformanceMode,
  currency: "local" | "base",
) {
  const isFallback =
    (mode === "pnl" || mode === "return") &&
    holding.holdingType !== HoldingType.CASH &&
    !(holding.isClosed ?? holding.quantity === 0) &&
    holding.totalGain?.[currency] == null &&
    (mode === "pnl" || holding.totalReturn?.[currency] == null) &&
    holding.realizedGain?.[currency] == null &&
    holding.costBasis?.[currency] != null &&
    holding.unrealizedGain?.[currency] != null;
  const view = isFallback ? "unrealized" : mode;
  const metric = {
    daily: "dayChange",
    unrealized: "unrealizedGain",
    pnl: "totalGain",
    return: "totalReturn",
  } as const;
  const key = metric[view];
  return {
    amount: holding[key]?.[currency],
    percent:
      currency === "base"
        ? getBaseHoldingPerformancePercentForMode(holding, view)
        : holding[`${key}Pct`],
    isFallback,
  };
}
