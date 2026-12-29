import { shouldResolveImportAsset } from "@/lib/activity-utils";
import { ImportFormat } from "@/lib/constants";
import type { ImportMappingData } from "@/lib/types";

import {
  activityTypeAllowedForImportProfile,
  isTransactionImportProfile,
  mergeActivityMappingsForImportProfile,
  type ActivityImportProfile,
} from "./activity-import-profile";
import { ACTIVITY_SKIP, isFieldMapped } from "./draft-utils";
import { importerForTemplate } from "./statement-importers";
import {
  findMappedActivityType,
  isinFallbackSymbol,
  validateTickerSymbol,
} from "./validation-utils";

export interface MappingBlockerInput {
  headers: string[];
  parsedRows: string[][];
  mapping: ImportMappingData;
  skippedRowIndexes: readonly number[];
  /** The account chosen in Upload, used for rows without one */
  accountId: string;
  accountIds: ReadonlySet<string>;
  importProfile: ActivityImportProfile;
  selectedTemplateId: string | null;
  detectedImporters: readonly string[];
}

/** What keeps a CSV file's mapping step from going on, each named so it can be shown. */
export interface MappingBlockers {
  noRowsIncluded: boolean;
  /** No account chosen in Upload and no account column */
  accountMissing: boolean;
  accountColumnNotInFile: boolean;
  /** Rows with a blank account, no account chosen in Upload and none assigned to blank rows */
  blankAccountRows: number;
  /** Account values in the file that are neither an account id nor assigned an account */
  unmappedAccounts: string[];
  importerNotRecognized: boolean;
  missingRequiredFields: ImportFormat[];
  /** Activity type values with no type, or one the import doesn't allow */
  unmappedActivityTypes: string[];
  /** Symbols that need a symbol chosen */
  unresolvedSymbols: string[];
}

function columnIndexes(value: string | string[] | undefined, headers: string[]) {
  if (!value) return [];
  return (Array.isArray(value) ? value : [value])
    .map((header) => headers.lastIndexOf(header))
    .filter((index) => index !== -1);
}

function firstValue(row: string[], indexes: number[]) {
  for (const index of indexes) {
    const value = row[index]?.trim();
    if (value) return value;
  }
  return undefined;
}

/** The fields that need a column: a price only without an amount to work it out from. */
export function getRequiredMappingFields(
  importProfile: ActivityImportProfile,
  fieldMappings: ImportMappingData["fieldMappings"],
  headers: string[],
): readonly ImportFormat[] {
  if (!isFieldMapped(fieldMappings[ImportFormat.AMOUNT], headers)) {
    return importProfile.requiredMappingFields;
  }
  return importProfile.requiredMappingFields.filter((field) => field !== ImportFormat.UNIT_PRICE);
}

/**
 * Everything that keeps the mapping step of a CSV or Excel file from going on: the
 * wizard can go on when none is left. Columns are found with lastIndexOf: when two
 * share a name, draft creation and the preview read the last one, so the check does too.
 */
export function getMappingBlockers({
  headers,
  parsedRows,
  mapping,
  skippedRowIndexes,
  accountId,
  accountIds,
  importProfile,
  selectedTemplateId,
  detectedImporters,
}: MappingBlockerInput): MappingBlockers {
  const blockers: MappingBlockers = {
    noRowsIncluded: false,
    accountMissing: false,
    accountColumnNotInFile: false,
    blankAccountRows: 0,
    unmappedAccounts: [],
    importerNotRecognized: false,
    missingRequiredFields: [],
    unmappedActivityTypes: [],
    unresolvedSymbols: [],
  };

  // Rows skipped in this step don't need their values mapped
  const skippedRows = new Set(skippedRowIndexes);
  const keptRows = parsedRows.filter((_, rowIndex) => !skippedRows.has(rowIndex));
  blockers.noRowsIncluded = keptRows.length === 0;

  const importer = importerForTemplate(selectedTemplateId);
  const activityTypeIndexes = importer
    ? []
    : columnIndexes(mapping.fieldMappings[ImportFormat.ACTIVITY_TYPE], headers);
  const activityMappings =
    !importer && isTransactionImportProfile(importProfile)
      ? mergeActivityMappingsForImportProfile(mapping.activityMappings, importProfile)
      : mapping.activityMappings || {};

  const accountMapping = mapping.fieldMappings[ImportFormat.ACCOUNT];
  if (!accountId && !accountMapping) {
    blockers.accountMissing = true;
  }
  if (accountMapping) {
    const accountIndexes = columnIndexes(accountMapping, headers);
    if (accountIndexes.length === 0) {
      blockers.accountColumnNotInFile = true;
    } else {
      const unmapped = new Set<string>();
      for (const row of keptRows) {
        const rawAccount = firstValue(row, accountIndexes);
        const mappedAccount = rawAccount
          ? (mapping.accountMappings?.[rawAccount] ??
            mapping.accountMappings?.[rawAccount.toLowerCase()])
          : mapping.accountMappings?.[""] || accountId;
        if (mappedAccount || (rawAccount && accountIds.has(rawAccount))) continue;

        // The generic importer drops rows mapped to Skip before resolving their account.
        const rawActivityType = firstValue(row, activityTypeIndexes);
        const mappedType = rawActivityType
          ? (findMappedActivityType(rawActivityType, activityMappings) as string | null)
          : null;
        if (mappedType === ACTIVITY_SKIP) continue;

        if (rawAccount) unmapped.add(rawAccount);
        else blockers.blankAccountRows += 1;
      }
      blockers.unmappedAccounts = Array.from(unmapped);
    }
  }

  // A built-in importer reads the columns and types itself: it needs only
  // accounts, and a file it recognizes.
  if (importer) {
    blockers.importerNotRecognized = !detectedImporters.includes(importer);
    return blockers;
  }

  blockers.missingRequiredFields = getRequiredMappingFields(
    importProfile,
    mapping.fieldMappings,
    headers,
  ).filter((field) => !isFieldMapped(mapping.fieldMappings[field], headers));

  // Every activity type value needs a type
  if (activityTypeIndexes.length > 0) {
    const uniqueValues = new Set<string>();
    keptRows.forEach((row) => {
      const value = firstValue(row, activityTypeIndexes);
      if (value) uniqueValues.add(value);
    });
    for (const value of uniqueValues) {
      const mappedType = findMappedActivityType(value, activityMappings) as string | null;
      if (
        !mappedType ||
        (mappedType !== ACTIVITY_SKIP &&
          !activityTypeAllowedForImportProfile(mappedType, importProfile))
      ) {
        blockers.unmappedActivityTypes.push(value);
      }
    }
  }

  // Every symbol that resolves to an asset needs a valid one (only for non-cash activities)
  if (!importProfile.assetResolutionEnabled) return blockers;
  const symbolIndexes = columnIndexes(mapping.fieldMappings[ImportFormat.SYMBOL], headers);
  if (symbolIndexes.length === 0) return blockers;

  const subtypeIndexes = columnIndexes(mapping.fieldMappings[ImportFormat.SUBTYPE], headers);
  const isinIndexes = columnIndexes(mapping.fieldMappings[ImportFormat.ISIN], headers);
  const symbolsNeedingResolution = new Set<string>();
  keptRows.forEach((row) => {
    const symbol = firstValue(row, symbolIndexes);
    if (!symbol) return;

    // Resolve activity type using explicit mappings only
    const csvActivityType = firstValue(row, activityTypeIndexes);
    const csvSubtype = firstValue(row, subtypeIndexes);
    if (csvActivityType) {
      const mappedType = findMappedActivityType(csvActivityType, mapping.activityMappings || {});
      if (mappedType && !shouldResolveImportAsset(mappedType, csvSubtype, symbol)) {
        return;
      }
    }

    // A row whose Symbol isn't a symbol resolves by its valid ISIN instead
    const isin = isinIndexes.map((index) => row[index]?.trim()).find(Boolean);
    if (isinFallbackSymbol(symbol, isin)) return;

    symbolsNeedingResolution.add(symbol);
  });
  blockers.unresolvedSymbols = Array.from(symbolsNeedingResolution).filter(
    (symbol) => !mapping.symbolMappings?.[symbol] && !validateTickerSymbol(symbol),
  );

  return blockers;
}

/** Whether anything keeps the mapping step from going on. */
export function hasMappingBlockers(blockers: MappingBlockers) {
  return (
    blockers.noRowsIncluded ||
    blockers.accountMissing ||
    blockers.accountColumnNotInFile ||
    blockers.blankAccountRows > 0 ||
    blockers.unmappedAccounts.length > 0 ||
    blockers.importerNotRecognized ||
    blockers.missingRequiredFields.length > 0 ||
    blockers.unmappedActivityTypes.length > 0 ||
    blockers.unresolvedSymbols.length > 0
  );
}
