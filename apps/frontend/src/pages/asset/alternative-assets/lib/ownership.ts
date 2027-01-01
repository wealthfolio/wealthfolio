/** The stored share, or null when missing or malformed, which the backend counts as 100%. */
export function storedOwnershipPct(metadata?: Record<string, unknown>): number | null {
  const stored = metadata?.ownership_pct;
  if (typeof stored === "number") return stored;
  // Match the whole text, as the backend does: parseFloat reads "50garbage" as 50.
  return typeof stored === "string" && /^[+-]?(\d+\.?\d*|\.\d+)$/.test(stored.trim())
    ? Number(stored)
    : null;
}

/** The user's share (0-100) of an asset or debt, or null when it counts in full. */
export function partialOwnershipPct(metadata?: Record<string, unknown>): number | null {
  const pct = storedOwnershipPct(metadata);
  return pct != null && pct < 100 ? Math.max(0, pct) : null;
}
