import { shouldResolveImportAsset } from "@/lib/activity-utils";
import { ImportFormat } from "@/lib/constants";
import type { ImportMappingData } from "@/lib/types";

import {
  activityTypeAllowedForImportProfile,
  isTransactionImportProfile,
  mergeActivityMappingsForImportProfile,
  type ActivityImportProfile,
} from "./activity-import-profile";
import { ACTIVITY_SKIP, isFieldMapped, primaryHeader } from "./draft-utils";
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

  const accountMapping = mapping.fieldMappings[ImportFormat.ACCOUNT];
  if (!accountId && !accountMapping) {
    blockers.accountMissing = true;
  }
  if (accountMapping) {
    const accountColumn = primaryHeader(accountMapping);
    const accountHeaderIndex = accountColumn ? headers.lastIndexOf(accountColumn) : -1;
    if (accountHeaderIndex === -1) {
      blockers.accountColumnNotInFile = true;
    } else {
      const unmapped = new Set<string>();
      for (const row of keptRows) {
        const rawAccount = row[accountHeaderIndex]?.trim();
        if (!rawAccount) {
          if (!accountId && !mapping.accountMappings?.[""]) blockers.blankAccountRows += 1;
          continue;
        }
        if (!accountIds.has(rawAccount) && !mapping.accountMappings?.[rawAccount]) {
          unmapped.add(rawAccount);
        }
      }
      blockers.unmappedAccounts = Array.from(unmapped);
    }
  }

  // A built-in importer reads the columns and types itself: it needs only
  // accounts, and a file it recognizes.
  const importer = importerForTemplate(selectedTemplateId);
  if (importer) {
    blockers.importerNotRecognized = !detectedImporters.includes(importer);
    return blockers;
  }

  blockers.missingRequiredFields = importProfile.requiredMappingFields.filter(
    (field) => !isFieldMapped(mapping.fieldMappings[field], headers),
  );

  // Every activity type value needs a type
  const activityTypeIndexes = columnIndexes(
    mapping.fieldMappings[ImportFormat.ACTIVITY_TYPE],
    headers,
  );
  if (activityTypeIndexes.length > 0) {
    const activityMappings = isTransactionImportProfile(importProfile)
      ? mergeActivityMappingsForImportProfile(mapping.activityMappings, importProfile)
      : mapping.activityMappings || {};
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
  const symbolColumn = primaryHeader(mapping.fieldMappings[ImportFormat.SYMBOL]);
  const symbolHeaderIndex = symbolColumn ? headers.lastIndexOf(symbolColumn) : -1;
  if (symbolHeaderIndex === -1) return blockers;

  const subtypeIndexes = columnIndexes(mapping.fieldMappings[ImportFormat.SUBTYPE], headers);
  const isinIndexes = columnIndexes(mapping.fieldMappings[ImportFormat.ISIN], headers);
  const symbolsNeedingResolution = new Set<string>();
  keptRows.forEach((row) => {
    const symbol = row[symbolHeaderIndex]?.trim();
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
