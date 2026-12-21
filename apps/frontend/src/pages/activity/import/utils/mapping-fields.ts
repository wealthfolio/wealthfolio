import { ActivityType, ImportFormat } from "@/lib/constants";
import type { CsvRowData } from "@/lib/types";

import { ACTIVITY_SKIP } from "./draft-utils";

/** The translated label of each field a column maps to. */
export const IMPORT_FIELD_LABEL_KEYS: Record<ImportFormat, string> = {
  [ImportFormat.DATE]: "activity:import.mapping.fieldLabels.date",
  [ImportFormat.ACCOUNT]: "activity:import.mapping.fieldLabels.account",
  [ImportFormat.ACTIVITY_TYPE]: "activity:import.mapping.fieldLabels.activityType",
  [ImportFormat.SYMBOL]: "activity:import.mapping.fieldLabels.symbol",
  [ImportFormat.ISIN]: "activity:import.mapping.fieldLabels.isin",
  [ImportFormat.QUANTITY]: "activity:import.mapping.fieldLabels.quantity",
  [ImportFormat.UNIT_PRICE]: "activity:import.mapping.fieldLabels.unitPrice",
  [ImportFormat.AMOUNT]: "activity:import.mapping.fieldLabels.amount",
  [ImportFormat.CURRENCY]: "activity:import.mapping.fieldLabels.currency",
  [ImportFormat.FEE]: "activity:import.mapping.fieldLabels.fee",
  [ImportFormat.TAX]: "activity:import.mapping.fieldLabels.tax",
  [ImportFormat.DESCRIPTION]: "activity:import.mapping.fieldLabels.description",
  [ImportFormat.PAYEE]: "activity:import.mapping.fieldLabels.payee",
  [ImportFormat.NOTES]: "activity:import.mapping.fieldLabels.notes",
  [ImportFormat.FX_RATE]: "activity:import.mapping.fieldLabels.fxRate",
  [ImportFormat.SUBTYPE]: "activity:import.mapping.fieldLabels.subtype",
  [ImportFormat.INSTRUMENT_TYPE]: "activity:import.mapping.fieldLabels.instrumentType",
};

/** What an optional field uses when no column is mapped to it. */
export function unmappedColumnLabelKey(field: ImportFormat) {
  return field === ImportFormat.CURRENCY
    ? "activity:import.mapping.accountCurrency"
    : field === ImportFormat.ACCOUNT
      ? "activity:import.mapping.defaultAccount"
      : "activity:import.mapping.ignore";
}

/** The activity types a file's value can be mapped to: the import's allowed ones, or all. */
export function mappableActivityTypes(allowedActivityTypes?: readonly ActivityType[]) {
  return Object.values(ActivityType).filter(
    (type) =>
      type !== ActivityType.UNKNOWN &&
      (!allowedActivityTypes || allowedActivityTypes.includes(type)),
  );
}

/** A value's mapped type when the import allows it, or skip; null when it still needs one. */
export function allowedMappedActivityType(
  mappedType: string | null,
  allowedActivityTypes?: readonly ActivityType[],
) {
  return mappedType === ACTIVITY_SKIP ||
    !allowedActivityTypes ||
    allowedActivityTypes.includes(mappedType as ActivityType)
    ? mappedType
    : null;
}

/** The first distinct non-blank values of a column, to show what it holds. */
export function columnSampleValues(rows: readonly CsvRowData[], header: string, limit = 3) {
  const samples: string[] = [];
  for (const row of rows) {
    const value = row[header]?.trim();
    if (value && !samples.includes(value)) {
      samples.push(value);
      if (samples.length >= limit) break;
    }
  }
  return samples;
}
