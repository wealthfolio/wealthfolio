import type { Asset } from "@/lib/types";

export interface SymbolFilterOption {
  /** Asset id. */
  value: string;
  /** Ticker and name, e.g. "AAPL · Apple Inc.". */
  label: string;
  /** Ticker alone, for the filter button. */
  badgeLabel: string;
}

/**
 * The Symbol filter's options, in label order. Assets that share a ticker and
 * name (one stock on two exchanges) also show their exchange and currency.
 */
export function buildSymbolFilterOptions(assets: Asset[]): SymbolFilterOption[] {
  const entries = assets.map((asset) => {
    const name = asset.name?.trim();
    const ticker = asset.displayCode?.trim() || asset.instrumentSymbol?.trim() || name || asset.id;
    return { asset, ticker, label: name && name !== ticker ? `${ticker} · ${name}` : ticker };
  });

  const labelCounts = new Map<string, number>();
  for (const { label } of entries) labelCounts.set(label, (labelCounts.get(label) ?? 0) + 1);

  return entries
    .map(({ asset, ticker, label }) => {
      const listing = [asset.exchangeName || asset.instrumentExchangeMic, asset.quoteCcy]
        .filter(Boolean)
        .join(", ");
      const isShared = (labelCounts.get(label) ?? 0) > 1;
      return {
        value: asset.id,
        label: isShared && listing ? `${label} (${listing})` : label,
        badgeLabel: ticker,
      };
    })
    .sort((a, b) => a.label.localeCompare(b.label));
}

/**
 * The saved asset ids that still have an option. An id whose asset is gone has
 * no row to untick, so it must not keep filtering the list. Returns `assetIds`
 * itself when nothing is dropped, so the list's page does not reset.
 */
export function keepListedAssetIds(assetIds: string[], options: SymbolFilterOption[]): string[] {
  const listed = new Set(options.map((option) => option.value));
  return assetIds.every((id) => listed.has(id))
    ? assetIds
    : assetIds.filter((id) => listed.has(id));
}
