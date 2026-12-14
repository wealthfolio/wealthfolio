import { HoldingType } from "@/lib/constants";
import { getCategoryLabel } from "@/lib/taxonomy-labels";
import type { Holding, HoldingTypeFilter } from "@/lib/types";
import type { TFunction } from "i18next";

// Sentinel for the synthetic cash pseudo-type. Must not collide with a real
// instrument_type taxonomy key ("CASH" is the key of the "Cash Balance" category).
export const CASH_HOLDING_TYPE_KEY = "__CASH__";

export interface HoldingTypeFilterOption {
  value: string;
  label: string;
}

export function getHoldingTypeFilterValue(holding: Holding): string | undefined {
  if (holding.holdingType === HoldingType.CASH) {
    return CASH_HOLDING_TYPE_KEY;
  }

  return holding.instrument?.classifications?.assetType?.key;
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

  return {
    value: assetType.key,
    label: t(`holdings:instrument_types.${assetType.key}`, {
      defaultValue: getCategoryLabel(t, assetType.taxonomyId, assetType.id, assetType.name),
    }),
  };
}

export function filterHoldingsByType(holdings: Holding[], selectedTypes: string[]): Holding[] {
  if (selectedTypes.length === 0) return holdings;

  const selectedTypeSet = new Set(selectedTypes);
  return holdings.filter((holding) => {
    const type = getHoldingTypeFilterValue(holding);
    return type ? selectedTypeSet.has(type) : false;
  });
}

/**
 * The backend form of a type selection; no selection means no filter. Every selected key stays in
 * `assetTypes`, as local filtering matches it against securities too (a custom category could use
 * the cash sentinel as its key); cash balances follow `includeCash` alone.
 */
export function toHoldingTypeFilter(selectedTypes: string[]): HoldingTypeFilter | undefined {
  if (selectedTypes.length === 0) return undefined;

  return {
    assetTypes: selectedTypes,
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
