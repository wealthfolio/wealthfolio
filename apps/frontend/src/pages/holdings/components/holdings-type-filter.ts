import { HoldingType } from "@/lib/constants";
import { getCategoryLabel } from "@/lib/taxonomy-labels";
import type { Holding } from "@/lib/types";
import type { TFunction } from "i18next";

// Sentinel for the synthetic cash pseudo-type. Must not collide with a real
// instrument_type taxonomy key ("CASH" is the key of the "Cash Balance" category).
export const CASH_HOLDING_TYPE_KEY = "__CASH__";

// Assets created before 3.14.0 keep the narrower type; new ones get the broader
// one. Both filter by the narrower, which saved table filters already name.
const GROUPED_TYPES: Record<string, string> = {
  EQUITY_SECURITY: "STOCK_COMMON",
  DIGITAL_ASSET: "CRYPTO_NATIVE",
};

export interface HoldingTypeFilterOption {
  value: string;
  label: string;
}

export function getHoldingTypeFilterValue(holding: Holding): string | undefined {
  if (holding.holdingType === HoldingType.CASH) {
    return CASH_HOLDING_TYPE_KEY;
  }

  const key = holding.instrument?.classifications?.assetType?.key;
  return key && (GROUPED_TYPES[key] ?? key);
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

  const value = GROUPED_TYPES[assetType.key] ?? assetType.key;
  return {
    value,
    label: t(`holdings:instrument_types.${value}`, {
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
