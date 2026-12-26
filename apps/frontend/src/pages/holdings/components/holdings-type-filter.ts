import { HoldingType } from "@/lib/constants";
import { getCategoryLabel } from "@/lib/taxonomy-labels";
import type { Holding, HoldingTypeFilter } from "@/lib/types";
import type { TFunction } from "i18next";

// Sentinel for the synthetic cash pseudo-type. Must not collide with a real
// instrument_type taxonomy key ("CASH" is the key of the "Cash Balance" category).
export const CASH_HOLDING_TYPE_KEY = "__CASH__";

// Assets created before 3.14.0 keep the narrower type; new ones get the broader
// one. Both filter by the narrower, which saved table filters already name.
const GROUPED_TYPES = new Map<string, string>([
  ["EQUITY_SECURITY", "STOCK_COMMON"],
  ["DIGITAL_ASSET", "CRYPTO_NATIVE"],
]);

export function normalizeHoldingTypeFilterValue(value: string): string {
  return GROUPED_TYPES.get(value) ?? value;
}

export function normalizeHoldingTypeFilterValues(values: string[]): string[] {
  return Array.from(new Set(values.map(normalizeHoldingTypeFilterValue)));
}

export interface HoldingTypeFilterOption {
  value: string;
  label: string;
}

export function getHoldingTypeFilterValue(holding: Holding): string | undefined {
  if (holding.holdingType === HoldingType.CASH) {
    return CASH_HOLDING_TYPE_KEY;
  }

  const key = holding.instrument?.classifications?.assetType?.key;
  return key ? normalizeHoldingTypeFilterValue(key) : key;
}

export function getHoldingTypeFilterOption(
  holding: Holding,
  t: TFunction,
): HoldingTypeFilterOption | undefined {
  if (holding.holdingType === HoldingType.CASH) {
    return { value: CASH_HOLDING_TYPE_KEY, label: t("holdings:cash") };
  }

  const assetType = holding.instrument?.classifications?.assetType;
  if (!assetType) return undefined;

  const value = normalizeHoldingTypeFilterValue(assetType.key);
  return {
    value,
    label: t(`holdings:instrument_types.${value}`, {
      defaultValue: getCategoryLabel(t, assetType.taxonomyId, assetType.id, assetType.name),
    }),
  };
}

export function matchesHoldingTypeFilter(
  holdingType: string | undefined,
  selectedTypes: string[],
): boolean {
  if (holdingType == null) return false;
  const normalizedHoldingType = normalizeHoldingTypeFilterValue(holdingType);
  return selectedTypes.some(
    (selected) => normalizeHoldingTypeFilterValue(selected) === normalizedHoldingType,
  );
}

export function filterHoldingsByType(holdings: Holding[], selectedTypes: string[]): Holding[] {
  if (selectedTypes.length === 0) return holdings;

  const selectedTypeSet = new Set(selectedTypes.map(normalizeHoldingTypeFilterValue));
  return holdings.filter((holding) => {
    const type = getHoldingTypeFilterValue(holding);
    return type ? selectedTypeSet.has(type) : false;
  });
}

/**
 * The backend form of a type selection; no selection means no filter. Every selected key stays in
 * `assetTypes`, as local filtering matches it against securities too (a custom category could use
 * the cash sentinel as its key); cash balances follow `includeCash` alone. The backend matches keys
 * exactly, so a grouped type also sends the keys grouped with it. An empty key never matches locally,
 * so it isn't sent; a selection of only that key still filters, matching nothing.
 */
export function toHoldingTypeFilter(selectedTypes: string[]): HoldingTypeFilter | undefined {
  if (selectedTypes.length === 0) return undefined;

  const groups = new Set(selectedTypes.map(normalizeHoldingTypeFilterValue));
  const groupedKeys = Array.from(GROUPED_TYPES)
    .filter(([, group]) => groups.has(group))
    .flatMap((entry) => entry);

  return {
    assetTypes: Array.from(new Set([...selectedTypes, ...groupedKeys])).filter(Boolean),
    includeCash: selectedTypes.includes(CASH_HOLDING_TYPE_KEY),
  };
}

/**
 * Drops selected types the current holdings don't include. A saved type that is no longer held
 * would otherwise filter out everything, with no option left to clear it.
 */
export function pruneHoldingTypes(
  selectedTypes: string[],
  options: HoldingTypeFilterOption[],
): string[] {
  const available = new Set(options.map((option) => option.value));
  return selectedTypes.filter((type) => available.has(type));
}
