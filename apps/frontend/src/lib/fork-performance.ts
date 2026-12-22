import type { Holding } from "@/lib/types";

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
