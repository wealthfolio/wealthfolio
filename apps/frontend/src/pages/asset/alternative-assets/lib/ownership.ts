/** The user's share (0-100) of an asset or debt, or null when it counts in full. */
export function partialOwnershipPct(metadata?: Record<string, unknown>): number | null {
  const stored = metadata?.ownership_pct;
  const pct = typeof stored === "string" ? parseFloat(stored) : stored;
  return typeof pct === "number" && pct < 100 ? Math.max(0, pct) : null;
}
