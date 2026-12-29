import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  getAccounts,
  deleteImportTemplate,
  listImportTemplates,
  parseStatement,
  saveImportTemplate,
} from "@/adapters";
import { stripBidiControls } from "@wealthfolio/ui/lib/formatting";
import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import {
  setMapping,
  setParseConfig,
  setParsedResult,
  setSelectedTemplate,
  setSkippedRows,
  setSuppressLinkedTemplate,
  useImportContext,
} from "../context";
import { computeFieldMappings, useImportMapping } from "./use-import-mapping";
import {
  autoMatchAccountMappings,
  collectCsvAccountValues,
  templateAccountMappings,
} from "../utils/account-matching";
import { ACTIVITY_SKIP, getHeaderFields, isFieldMapped } from "../utils/draft-utils";
import {
  validateTickerSymbol,
  findMappedActivityType,
  isinFallbackSymbol,
} from "../utils/validation-utils";
import {
  createDefaultActivityMapping,
  createDefaultParseConfig,
  isDefaultActivityTemplateId,
  prependDefaultActivityTemplate,
} from "../utils/default-activity-template";
import { mergeDetectedParseConfig } from "../utils/import-flow-utils";
import { getMappingBlockers, getRequiredMappingFields } from "../utils/mapping-blockers";
import { asImporterTemplate, importerForTemplate } from "../utils/statement-importers";
import {
  activityTypeAllowedForImportProfile,
  getActivityImportProfileForImportContext,
  getActivityTypeLabelForImportProfile,
  isTransactionImportProfile,
  mergeActivityMappingsForImportProfile,
  sanitizeImportMappingForProfile,
} from "../utils/activity-import-profile";

import { shouldResolveImportAsset } from "@/lib/activity-utils";
import { ImportFormat, type ActivityType } from "@/lib/constants";
import { generateId } from "@/lib/id";
import { QueryKeys } from "@/lib/query-keys";
import type { Account, CsvRowData, ImportTemplateData } from "@/lib/types";
import { ImportType } from "@/lib/types";

interface SaveTemplateOptions {
  /** Called once the template is saved, e.g. to close the form it was named in */
  onSuccess?: () => void;
}

/**
 * The mapping step's state, derived values and handlers for a CSV or Excel file,
 * shared by its desktop table and its phone field list.
 */
export function useMappingStepModel() {
  const { state, dispatch } = useImportContext();
  const { t } = useTranslation();
  const { headers, parsedRows, mapping, accountId, skippedRowIndexes } = state;
  const queryClient = useQueryClient();
  const [templateName, setTemplateName] = useState(mapping?.name ?? "");
  const [templateError, setTemplateError] = useState<string | null>(null);

  // Fetch accounts
  const { data: accounts = [] } = useQuery<Account[], Error>({
    queryKey: [QueryKeys.ACCOUNTS],
    queryFn: () => getAccounts(),
  });
  const selectedAccount = useMemo(
    () => accounts.find((account) => account.id === accountId) ?? null,
    [accountId, accounts],
  );
  const initialImportProfile = useMemo(
    () =>
      getActivityImportProfileForImportContext({
        defaultAccountId: accountId,
        accounts,
      }),
    [accountId, accounts],
  );
  const baselineParseConfig = useMemo(
    () => createDefaultParseConfig(selectedAccount?.currency),
    [selectedAccount?.currency],
  );

  // Convert string[][] to CsvRowData[]
  const data: CsvRowData[] = useMemo(() => {
    return parsedRows.map((row, index) => {
      const rowData: CsvRowData = { lineNumber: String(index + 1) };
      headers.forEach((header, colIndex) => {
        rowData[header] = row[colIndex] || "";
      });
      return rowData;
    });
  }, [parsedRows, headers]);

  // Rows skipped here are left out of the mapping checks below and of the import
  const skippedRowSet = useMemo(() => new Set(skippedRowIndexes), [skippedRowIndexes]);
  const keptData = useMemo(
    () => data.filter((_, rowIndex) => !skippedRowSet.has(rowIndex)),
    [data, skippedRowSet],
  );
  // Rows go by position in parsedRows: a CSV column named "lineNumber" replaces row.lineNumber
  const rowPositions = useMemo(() => new Map(data.map((row, rowIndex) => [row, rowIndex])), [data]);
  const rowIndexOf = useCallback((row: CsvRowData) => rowPositions.get(row) ?? -1, [rowPositions]);
  const rowNumberOf = useCallback((row: CsvRowData) => rowIndexOf(row) + 1, [rowIndexOf]);

  // Use the import mapping hook
  const {
    mapping: localMapping,
    updateMapping,
    handleColumnMapping,
    handleActivityTypeMapping,
    handleSymbolMapping,
    handleAccountIdMapping,
  } = useImportMapping({
    accountId,
    defaultMapping: mapping || createDefaultActivityMapping(accountId || "", initialImportProfile),
  });

  const importProfile = useMemo(
    () =>
      getActivityImportProfileForImportContext({
        defaultAccountId: accountId,
        accounts,
        headers,
        parsedRows,
        fieldMappings: localMapping.fieldMappings,
        accountMappings: localMapping.accountMappings,
      }),
    [
      accountId,
      accounts,
      headers,
      localMapping.accountMappings,
      localMapping.fieldMappings,
      parsedRows,
    ],
  );
  const getActivityTypeLabel = useCallback(
    (activityType: ActivityType) =>
      getActivityTypeLabelForImportProfile(activityType, importProfile, t),
    [importProfile, t],
  );

  const effectiveActivityMappings = useMemo(
    () =>
      isTransactionImportProfile(importProfile)
        ? mergeActivityMappingsForImportProfile(localMapping.activityMappings, importProfile)
        : localMapping.activityMappings,
    [importProfile, localMapping.activityMappings],
  );

  const displayMapping = useMemo(
    () =>
      effectiveActivityMappings === localMapping.activityMappings
        ? localMapping
        : { ...localMapping, activityMappings: effectiveActivityMappings },
    [effectiveActivityMappings, localMapping],
  );

  const { data: allTemplates = [] } = useQuery<ImportTemplateData[], Error>({
    queryKey: [QueryKeys.IMPORT_TEMPLATES],
    queryFn: listImportTemplates,
  });
  const templates = useMemo(
    () =>
      prependDefaultActivityTemplate(
        allTemplates.filter((t) => t.kind === ImportType.ACTIVITY),
        importProfile,
      ),
    [allTemplates, importProfile],
  );
  const effectiveSelectedTemplateId = state.selectedTemplateId ?? templates[0]?.id ?? null;
  // A built-in importer reads the file itself; the step only assigns accounts.
  const importer = importerForTemplate(state.selectedTemplateId);

  // Sync localMapping to context whenever it changes (covers auto-detection, user edits, etc.)
  useEffect(() => {
    dispatch(setMapping(localMapping));
  }, [localMapping, dispatch]);

  useEffect(() => {
    setTemplateName(localMapping.name ?? "");
  }, [localMapping.name]);

  // Helper to get mapped value from row (supports fallback columns)
  const getMappedValue = useCallback(
    (row: CsvRowData, field: ImportFormat): string => {
      const mapping = localMapping.fieldMappings[field];
      if (!mapping) return "";
      if (Array.isArray(mapping)) {
        for (const h of mapping) {
          const val = row[h]?.trim();
          if (val) return val;
        }
        return "";
      }
      return row[mapping] || "";
    },
    [localMapping.fieldMappings],
  );

  // Picking the account column resolves its values against existing accounts, so an
  // exact match needs no manual assignment.
  const handleColumnMappingWithAccountMatch = useCallback(
    (field: ImportFormat, value: string) => {
      handleColumnMapping(field, value);
      if (field !== ImportFormat.ACCOUNT) return;

      const currentMappings = localMapping.accountMappings;
      const accountMappings = autoMatchAccountMappings(
        collectCsvAccountValues(parsedRows, headers, value.trim()),
        accounts,
        currentMappings,
      );
      if (accountMappings !== currentMappings) {
        updateMapping({ accountMappings });
      }
    },
    [
      accounts,
      handleColumnMapping,
      headers,
      localMapping.accountMappings,
      parsedRows,
      updateMapping,
    ],
  );

  // Check if all required fields are mapped
  const requiredFields = getRequiredMappingFields(
    importProfile,
    localMapping.fieldMappings,
    headers,
  );
  const requiredFieldsMapped = requiredFields.every((field) =>
    isFieldMapped(localMapping.fieldMappings[field], headers),
  );

  // Count how many fields are mapped
  const visibleFieldSet = useMemo(
    () => new Set(importProfile.visibleMappingFields),
    [importProfile.visibleMappingFields],
  );
  const mappedFieldsCount = Object.entries(localMapping.fieldMappings).filter(
    ([field, headerName]) =>
      visibleFieldSet.has(field as ImportFormat) && isFieldMapped(headerName, headers),
  ).length;
  const totalFields = importProfile.visibleMappingFields.length;

  // CSV columns the import leaves out: those no field lists, fallback columns included.
  // Parsed headers are unique, so a name identifies one column.
  const unusedHeaders = useMemo(() => {
    const headerFields = getHeaderFields(
      localMapping.fieldMappings,
      importProfile.visibleMappingFields,
    );
    return headers.filter((header) => !headerFields.has(header));
  }, [headers, importProfile.visibleMappingFields, localMapping.fieldMappings]);

  // Symbols validation — skip rows where symbol is not required
  const { distinctSymbols, invalidSymbols } = useMemo(() => {
    const needed = new Set<string>();
    const invalid = new Set<string>();

    if (!importProfile.assetResolutionEnabled) {
      return { distinctSymbols: [], invalidSymbols: [] };
    }

    keptData.forEach((row) => {
      const symbol = getMappedValue(row, ImportFormat.SYMBOL)?.trim();
      if (!symbol) return;

      const csvType = getMappedValue(row, ImportFormat.ACTIVITY_TYPE)?.trim();
      const csvSubtype = getMappedValue(row, ImportFormat.SUBTYPE)?.trim();
      const appType = csvType
        ? findMappedActivityType(csvType, effectiveActivityMappings || {})
        : null;

      if (appType && !shouldResolveImportAsset(appType, csvSubtype, symbol)) {
        return;
      }

      needed.add(symbol);
      if (
        !validateTickerSymbol(symbol) &&
        !isinFallbackSymbol(symbol, getMappedValue(row, ImportFormat.ISIN))
      ) {
        invalid.add(symbol);
      }
    });

    return {
      distinctSymbols: Array.from(needed),
      invalidSymbols: Array.from(invalid),
    };
  }, [keptData, effectiveActivityMappings, getMappedValue, importProfile.assetResolutionEnabled]);

  // A generic import doesn't assign accounts to rows whose activity type maps to Skip.
  const accountRows = useMemo(() => {
    if (
      importer ||
      !localMapping.fieldMappings[ImportFormat.ACCOUNT] ||
      !effectiveActivityMappings?.[ACTIVITY_SKIP]?.length
    ) {
      return keptData;
    }
    return keptData.filter((row) => {
      const csvType = getMappedValue(row, ImportFormat.ACTIVITY_TYPE).trim();
      const mappedType = csvType
        ? (findMappedActivityType(csvType, effectiveActivityMappings) as string | null)
        : null;
      return mappedType !== ACTIVITY_SKIP;
    });
  }, [effectiveActivityMappings, getMappedValue, importer, keptData, localMapping.fieldMappings]);

  // Account ID mappings
  const distinctAccountIds = useMemo(() => {
    if (!localMapping.fieldMappings[ImportFormat.ACCOUNT]) return [];
    return Array.from(
      new Set(
        accountRows
          .map((row) => getMappedValue(row, ImportFormat.ACCOUNT)?.trim() || "")
          .filter(Boolean),
      ),
    );
  }, [accountRows, localMapping.fieldMappings, getMappedValue]);

  const validAccountIds = useMemo(() => new Set(accounts.map((account) => account.id)), [accounts]);
  const invalidAccounts = useMemo(() => {
    return distinctAccountIds.filter(
      (account) => !validAccountIds.has(account) && !localMapping.accountMappings?.[account],
    );
  }, [distinctAccountIds, localMapping.accountMappings, validAccountIds]);

  const missingAccountRowsCount = useMemo(() => {
    if (
      !localMapping.fieldMappings[ImportFormat.ACCOUNT] ||
      accountId ||
      localMapping.accountMappings?.[""]
    ) {
      return 0;
    }

    return accountRows.reduce((count, row) => {
      return getMappedValue(row, ImportFormat.ACCOUNT)?.trim() ? count : count + 1;
    }, 0);
  }, [
    accountId,
    accountRows,
    getMappedValue,
    localMapping.accountMappings,
    localMapping.fieldMappings,
  ]);

  const missingAccountRows = useMemo(() => {
    if (
      !localMapping.fieldMappings[ImportFormat.ACCOUNT] ||
      accountId ||
      localMapping.accountMappings?.[""]
    ) {
      return [];
    }

    return accountRows.filter((row) => !getMappedValue(row, ImportFormat.ACCOUNT)?.trim());
  }, [
    accountId,
    accountRows,
    getMappedValue,
    localMapping.accountMappings,
    localMapping.fieldMappings,
  ]);

  // Activity type mappings
  const { distinctActivityTypes } = useMemo(() => {
    const activityTypeMap = new Map<string, { row: CsvRowData; count: number }>();

    keptData.forEach((row) => {
      const csvType = getMappedValue(row, ImportFormat.ACTIVITY_TYPE);
      if (!csvType) return;

      const normalizedCsvType = csvType.trim();
      if (!activityTypeMap.has(normalizedCsvType)) {
        activityTypeMap.set(normalizedCsvType, { row, count: 1 });
      } else {
        const current = activityTypeMap.get(normalizedCsvType)!;
        activityTypeMap.set(normalizedCsvType, { ...current, count: current.count + 1 });
      }
    });

    return {
      distinctActivityTypes: Array.from(activityTypeMap.entries()).map(([type, d]) => ({
        csvType: type,
        row: d.row,
        count: d.count,
        appType: (() => {
          const mapped = findMappedActivityType(type, effectiveActivityMappings || {}) as
            | string
            | null;
          return mapped === ACTIVITY_SKIP ||
            activityTypeAllowedForImportProfile(mapped, importProfile)
            ? mapped
            : null;
        })(),
      })),
    };
  }, [keptData, effectiveActivityMappings, getMappedValue, importProfile]);

  // Count unmapped items
  const activitiesToMapCount = useMemo(() => {
    return distinctActivityTypes.filter((activity) => !activity.appType).length;
  }, [distinctActivityTypes]);

  const accountsToMapCount = useMemo(() => {
    if (!localMapping.fieldMappings[ImportFormat.ACCOUNT]) return 0;
    return invalidAccounts.length;
  }, [localMapping.fieldMappings, invalidAccounts]);

  const accountsReady = useMemo(() => {
    if (localMapping.fieldMappings[ImportFormat.ACCOUNT]) {
      return accountsToMapCount === 0 && missingAccountRowsCount === 0;
    }

    return Boolean(accountId);
  }, [accountId, accountsToMapCount, localMapping.fieldMappings, missingAccountRowsCount]);

  const accountsDescription = useMemo(() => {
    if (!localMapping.fieldMappings[ImportFormat.ACCOUNT]) {
      return accountId
        ? t("activity:import.mapping.usingSelectedAccount")
        : t("activity:import.mapping.selectDefaultOrColumn");
    }

    if (missingAccountRowsCount > 0) {
      return t("activity:import.mapping.missingAccountRows", { count: missingAccountRowsCount });
    }

    if (localMapping.fieldMappings[ImportFormat.ACCOUNT] && localMapping.accountMappings?.[""]) {
      return t("activity:import.mapping.blankAccountRowsAssigned");
    }

    if (distinctAccountIds.length > 0) {
      return t("activity:import.mapping.mappedCount", {
        mapped: distinctAccountIds.length - accountsToMapCount,
        total: distinctAccountIds.length,
      });
    }

    return accountId
      ? t("activity:import.mapping.usingSelectedForAll")
      : t("activity:import.mapping.noUnmappedAccountIds");
  }, [
    accountId,
    accountsToMapCount,
    distinctAccountIds.length,
    localMapping.accountMappings,
    localMapping.fieldMappings,
    missingAccountRowsCount,
    t,
  ]);

  const symbolsToMapCount = useMemo(() => {
    if (!importProfile.assetResolutionEnabled) return 0;

    const unresolved = new Set<string>();
    keptData.forEach((row) => {
      const symbol = getMappedValue(row, ImportFormat.SYMBOL)?.trim();
      if (!symbol) return;

      const csvType = getMappedValue(row, ImportFormat.ACTIVITY_TYPE)?.trim();
      const csvSubtype = getMappedValue(row, ImportFormat.SUBTYPE)?.trim();
      const appType = csvType
        ? findMappedActivityType(csvType, effectiveActivityMappings || {})
        : null;

      if (appType && !shouldResolveImportAsset(appType, csvSubtype, symbol)) {
        return;
      }
      if (
        validateTickerSymbol(symbol) ||
        localMapping.symbolMappings?.[symbol] ||
        isinFallbackSymbol(symbol, getMappedValue(row, ImportFormat.ISIN))
      ) {
        return;
      }
      unresolved.add(symbol);
    });
    return unresolved.size;
  }, [
    keptData,
    getMappedValue,
    importProfile.assetResolutionEnabled,
    localMapping.symbolMappings,
    effectiveActivityMappings,
  ]);

  // Data to display in mapping table (prioritize rows needing mapping, exclude cash-only symbols)
  const nonCashSymbolSet = useMemo(() => new Set(distinctSymbols), [distinctSymbols]);

  const { distinctSymbolRows } = useMemo(() => {
    const symbolMap = new Map<string, { row: CsvRowData; count: number }>();

    keptData.forEach((row) => {
      const symbol = getMappedValue(row, ImportFormat.SYMBOL)?.trim();
      if (!symbol) return;

      // Skip symbols that only appear on cash activity rows
      if (!nonCashSymbolSet.has(symbol)) return;

      if (!symbolMap.has(symbol)) {
        symbolMap.set(symbol, { row, count: 1 });
      } else {
        const current = symbolMap.get(symbol)!;
        symbolMap.set(symbol, { ...current, count: current.count + 1 });
      }
    });

    return {
      distinctSymbolRows: Array.from(symbolMap.entries()).map(([symbol, d]) => ({
        symbol,
        row: d.row,
        count: d.count,
        isValid: !invalidSymbols.includes(symbol),
        mappedSymbol: localMapping.symbolMappings?.[symbol],
      })),
    };
  }, [keptData, getMappedValue, invalidSymbols, localMapping.symbolMappings, nonCashSymbolSet]);

  const { distinctAccountRows } = useMemo(() => {
    const accountMap = new Map<string, { row: CsvRowData; count: number }>();

    accountRows.forEach((row) => {
      const account = getMappedValue(row, ImportFormat.ACCOUNT)?.trim() || "";
      if (!account) return;

      if (!accountMap.has(account)) {
        accountMap.set(account, { row, count: 1 });
      } else {
        const current = accountMap.get(account)!;
        accountMap.set(account, { ...current, count: current.count + 1 });
      }
    });

    return {
      distinctAccountRows: Array.from(accountMap.entries()).map(([account, d]) => ({
        accountId: account,
        row: d.row,
        count: d.count,
        isValid: !invalidAccounts.includes(account),
        mappedAccount: localMapping.accountMappings?.[account],
      })),
    };
  }, [accountRows, getMappedValue, invalidAccounts, localMapping.accountMappings]);

  const dataToMap = useMemo(() => {
    const rowsNeedingMapping = new Set<CsvRowData>();
    const processedRows = new Set<CsvRowData>();

    distinctActivityTypes.forEach(({ row, appType }) => {
      processedRows.add(row);
      if (!appType) {
        rowsNeedingMapping.add(row);
      }
    });

    distinctSymbolRows.forEach(({ row, isValid, mappedSymbol }) => {
      processedRows.add(row);
      if (!isValid && !mappedSymbol) {
        rowsNeedingMapping.add(row);
      }
    });

    distinctAccountRows.forEach(({ row, isValid, mappedAccount }) => {
      processedRows.add(row);
      if (!isValid && !mappedAccount) {
        rowsNeedingMapping.add(row);
      }
    });

    missingAccountRows.forEach((row) => {
      processedRows.add(row);
      rowsNeedingMapping.add(row);
    });

    return Array.from(processedRows).sort((a, b) => {
      const aNeedsMapping = rowsNeedingMapping.has(a);
      const bNeedsMapping = rowsNeedingMapping.has(b);

      // Unmapped rows first
      if (aNeedsMapping !== bNeedsMapping) {
        return aNeedsMapping ? -1 : 1;
      }

      // Within unmapped: group by activity type
      if (aNeedsMapping && bNeedsMapping) {
        const aType = getMappedValue(a, ImportFormat.ACTIVITY_TYPE);
        const bType = getMappedValue(b, ImportFormat.ACTIVITY_TYPE);
        if (aType !== bType) return aType.localeCompare(bType);
      }

      return rowIndexOf(a) - rowIndexOf(b);
    });
  }, [
    distinctActivityTypes,
    distinctSymbolRows,
    distinctAccountRows,
    missingAccountRows,
    rowIndexOf,
  ]);

  // Filters on the raw CSV values. With any filter on, the preview lists every matching
  // row, skipped ones included, instead of one example row per value.
  const [typeFilter, setTypeFilter] = useState<Set<string>>(new Set());
  const [symbolFilter, setSymbolFilter] = useState<Set<string>>(new Set());
  const [accountFilter, setAccountFilter] = useState<Set<string>>(new Set());
  const [statusFilter, setStatusFilter] = useState<Set<string>>(new Set());
  const hasActiveFilters =
    typeFilter.size > 0 || symbolFilter.size > 0 || accountFilter.size > 0 || statusFilter.size > 0;
  const skippedCount = data.length - keptData.length;

  const filterOptions = useMemo(() => {
    const valueOptions = (field: ImportFormat) => {
      if (!visibleFieldSet.has(field)) return [];
      const counts = new Map<string, number>();
      data.forEach((row) => {
        const value = getMappedValue(row, field)?.trim();
        if (value) counts.set(value, (counts.get(value) ?? 0) + 1);
      });
      return Array.from(counts, ([value, count]) => ({ label: value, value, count })).sort((a, b) =>
        a.label.localeCompare(b.label),
      );
    };
    return {
      types: valueOptions(ImportFormat.ACTIVITY_TYPE),
      symbols: valueOptions(ImportFormat.SYMBOL),
      accounts: valueOptions(ImportFormat.ACCOUNT),
      statuses: [
        { label: t("activity:import.review.statusSkipped"), value: "skipped", count: skippedCount },
        {
          label: t("activity:import.mapping.statusIncluded"),
          value: "included",
          count: keptData.length,
        },
      ],
    };
  }, [data, getMappedValue, keptData.length, skippedCount, t, visibleFieldSet]);

  const filteredRows = useMemo(() => {
    if (!hasActiveFilters) return [];
    const matches = (filter: Set<string>, row: CsvRowData, field: ImportFormat) =>
      filter.size === 0 || filter.has(getMappedValue(row, field)?.trim());
    return data.filter(
      (row, rowIndex) =>
        (statusFilter.size === 0 ||
          statusFilter.has(skippedRowSet.has(rowIndex) ? "skipped" : "included")) &&
        matches(typeFilter, row, ImportFormat.ACTIVITY_TYPE) &&
        matches(symbolFilter, row, ImportFormat.SYMBOL) &&
        matches(accountFilter, row, ImportFormat.ACCOUNT),
    );
  }, [
    accountFilter,
    data,
    getMappedValue,
    hasActiveFilters,
    skippedRowSet,
    statusFilter,
    symbolFilter,
    typeFilter,
  ]);

  // Unticked rows stay listed after the example rows, so they can be ticked again
  const previewRows = useMemo(
    () =>
      hasActiveFilters
        ? filteredRows
        : [...dataToMap, ...data.filter((_, rowIndex) => skippedRowSet.has(rowIndex))],
    [data, dataToMap, filteredRows, hasActiveFilters, skippedRowSet],
  );

  // The header checkbox covers every matching row with a filter on, and every row without one
  const { headerRowIndexes, includedRowsState } = useMemo(() => {
    const indexes = (hasActiveFilters ? filteredRows : data).map(rowIndexOf);
    const skipped = indexes.filter((rowIndex) => skippedRowSet.has(rowIndex)).length;
    const state: "all" | "some" | "none" =
      skipped === 0 ? "all" : skipped === indexes.length ? "none" : "some";
    return { headerRowIndexes: indexes, includedRowsState: state };
  }, [data, filteredRows, hasActiveFilters, rowIndexOf, skippedRowSet]);

  const updateSkippedRows = useCallback(
    (rowIndexes: number[], skip: boolean) => {
      const next = new Set(skippedRowSet);
      rowIndexes.forEach((rowIndex) => (skip ? next.add(rowIndex) : next.delete(rowIndex)));
      dispatch(setSkippedRows(Array.from(next).sort((a, b) => a - b)));
    },
    [dispatch, skippedRowSet],
  );
  const isRowIncluded = useCallback(
    (row: CsvRowData) => !skippedRowSet.has(rowIndexOf(row)),
    [rowIndexOf, skippedRowSet],
  );
  const setRowIncluded = useCallback(
    (row: CsvRowData, included: boolean) => updateSkippedRows([rowIndexOf(row)], !included),
    [rowIndexOf, updateSkippedRows],
  );
  const setHeaderRowsIncluded = useCallback(
    (included: boolean) => updateSkippedRows(headerRowIndexes, !included),
    [headerRowIndexes, updateSkippedRows],
  );
  const clearFilters = useCallback(() => {
    setTypeFilter(new Set());
    setSymbolFilter(new Set());
    setAccountFilter(new Set());
    setStatusFilter(new Set());
  }, []);

  // CSV data for raw file viewer
  const csvData = useMemo(() => {
    return [
      { id: 0, content: headers.join(","), isValid: true },
      ...data.map((rowData, index) => ({
        id: index + 1,
        content: headers.map((header) => rowData[header] || "").join(","),
        isValid: true,
      })),
    ];
  }, [data, headers]);

  const saveTemplateMutation = useMutation({
    mutationFn: saveImportTemplate,
    onSuccess: (savedTemplate) => {
      setTemplateError(null);
      dispatch(setSelectedTemplate(savedTemplate.id, savedTemplate.scope));
      updateMapping({
        name: savedTemplate.name,
        parseConfig: savedTemplate.parseConfig,
      });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.IMPORT_TEMPLATES] });
    },
    onError: (error) => {
      setTemplateError(
        error instanceof Error ? error.message : t("activity:import.template.failedToSave"),
      );
    },
  });

  const deleteTemplateMutation = useMutation({
    mutationFn: deleteImportTemplate,
    onSuccess: () => {
      setTemplateError(null);
      dispatch(setSelectedTemplate(null, null));
      setTemplateName(localMapping.name ?? "");
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.IMPORT_TEMPLATES] });
    },
    onError: (error) => {
      setTemplateError(
        error instanceof Error ? error.message : t("activity:import.template.failedToDelete"),
      );
    },
  });

  const applyTemplate = useCallback(
    async (templateId: string) => {
      try {
        const isDefaultTemplate = isDefaultActivityTemplateId(templateId);
        if (templateId === "__custom__") {
          dispatch(setSelectedTemplate(null, null));
          setTemplateError(null);
          return;
        }

        const picked = templates.find((item) => item.id === templateId);
        if (!picked) {
          setTemplateError(t("activity:import.template.notAvailable"));
          return;
        }
        // An importer reads the file as the export writes it: default settings.
        const isImporter = importerForTemplate(picked.id) !== undefined;
        const template = asImporterTemplate(picked);

        setTemplateError(null);

        let nextHeaders = headers;
        let nextRows = parsedRows;
        let nextParseConfig: typeof state.parseConfig =
          isDefaultTemplate || isImporter
            ? baselineParseConfig
            : template.parseConfig
              ? ({ ...state.parseConfig, ...template.parseConfig } as typeof state.parseConfig)
              : state.parseConfig;

        dispatch(setParseConfig(nextParseConfig));
        dispatch(setSuppressLinkedTemplate(false));

        if (state.file) {
          const parsed = await parseStatement(state.file, nextParseConfig);
          nextHeaders = parsed.headers;
          nextRows = parsed.rows;
          nextParseConfig = mergeDetectedParseConfig(nextParseConfig, parsed.detectedConfig);
          dispatch(setParsedResult(parsed));
          dispatch(setParseConfig(nextParseConfig));
        }

        const nextFieldMappings = computeFieldMappings(
          nextHeaders,
          template.fieldMappings,
          importProfile,
        );
        // Rows that name no account go to this import's account, as when the
        // upload step is left: never to the one the template was saved in.
        const templateAccounts = templateAccountMappings(template.accountMappings);

        updateMapping(
          sanitizeImportMappingForProfile(
            {
              accountId: accountId || "",
              name: isDefaultActivityTemplateId(template.id) || isImporter ? "" : template.name,
              fieldMappings: nextFieldMappings,
              activityMappings: isTransactionImportProfile(importProfile)
                ? mergeActivityMappingsForImportProfile(template.activityMappings, importProfile)
                : template.activityMappings,
              symbolMappings: template.symbolMappings,
              accountMappings: autoMatchAccountMappings(
                collectCsvAccountValues(
                  nextRows,
                  nextHeaders,
                  nextFieldMappings[ImportFormat.ACCOUNT],
                ),
                accounts,
                !nextFieldMappings[ImportFormat.ACCOUNT] && accountId
                  ? { ...templateAccounts, "": accountId }
                  : templateAccounts,
              ),
              symbolMappingMeta: template.symbolMappingMeta || {},
              parseConfig: nextParseConfig,
            },
            importProfile,
          ),
        );
        dispatch(setSelectedTemplate(template.id, template.scope));
      } catch (error) {
        setTemplateError(
          error instanceof Error ? error.message : t("activity:import.template.failedToApply"),
        );
      }
    },
    [
      accountId,
      accounts,
      baselineParseConfig,
      dispatch,
      headers,
      importProfile,
      parsedRows,
      state.file,
      state.parseConfig,
      templates,
      updateMapping,
      t,
    ],
  );

  const buildTemplatePayload = useCallback(
    (id: string): ImportTemplateData => {
      const mappingToSave = isTransactionImportProfile(importProfile)
        ? { ...localMapping, activityMappings: effectiveActivityMappings }
        : localMapping;
      const sanitized = sanitizeImportMappingForProfile(mappingToSave, importProfile);
      return {
        id,
        name: templateName.trim(),
        scope: "USER",
        kind: ImportType.ACTIVITY,
        fieldMappings: sanitized.fieldMappings,
        activityMappings: sanitized.activityMappings,
        symbolMappings: sanitized.symbolMappings,
        accountMappings: templateAccountMappings(localMapping.accountMappings),
        symbolMappingMeta: sanitized.symbolMappingMeta ?? {},
        parseConfig: state.parseConfig,
      };
    },
    [effectiveActivityMappings, importProfile, localMapping, state.parseConfig, templateName],
  );

  const handleSaveTemplate = useCallback(
    (options?: SaveTemplateOptions) => {
      const name = templateName.trim();
      if (!name) {
        setTemplateError(t("activity:import.template.nameRequired"));
        return;
      }

      const templateId =
        state.selectedTemplateId && state.selectedTemplateScope === "USER"
          ? state.selectedTemplateId
          : generateId();

      saveTemplateMutation.mutate(buildTemplatePayload(templateId), {
        onSuccess: options?.onSuccess,
      });
    },
    [
      buildTemplatePayload,
      saveTemplateMutation,
      state.selectedTemplateId,
      state.selectedTemplateScope,
      templateName,
      t,
    ],
  );

  const handleSaveAsNewTemplate = useCallback(
    (options?: SaveTemplateOptions) => {
      const name = templateName.trim();
      if (!name) {
        setTemplateError(t("activity:import.template.nameRequired"));
        return;
      }

      saveTemplateMutation.mutate(buildTemplatePayload(generateId()), {
        onSuccess: options?.onSuccess,
      });
    },
    [buildTemplatePayload, saveTemplateMutation, templateName, t],
  );

  const handleDeleteTemplate = useCallback(() => {
    if (!state.selectedTemplateId || state.selectedTemplateScope !== "USER") {
      return;
    }
    if (
      // A native dialog draws its own text: no bidi isolation marks.
      !window.confirm(
        stripBidiControls(
          t("activity:import.template.deleteConfirm", { name: templateName || localMapping.name }),
        ),
      )
    ) {
      return;
    }
    deleteTemplateMutation.mutate(state.selectedTemplateId);
  }, [
    deleteTemplateMutation,
    localMapping.name,
    state.selectedTemplateId,
    state.selectedTemplateScope,
    templateName,
    t,
  ]);

  // Typing a template name also names the mapping, so saving keeps it
  const changeTemplateName = useCallback(
    (name: string) => {
      setTemplateName(name);
      setTemplateError(null);
      updateMapping({ name });
    },
    [updateMapping],
  );

  // The fields that read each column, so a column picker can name a column's other fields
  const headerFields = useMemo(
    () => getHeaderFields(localMapping.fieldMappings, importProfile.visibleMappingFields),
    [importProfile.visibleMappingFields, localMapping.fieldMappings],
  );

  // What keeps the wizard from going on, by the rules its Next button follows
  const blockers = useMemo(
    () =>
      getMappingBlockers({
        headers,
        parsedRows,
        mapping: localMapping,
        skippedRowIndexes,
        accountId,
        accountIds: validAccountIds,
        importProfile,
        selectedTemplateId: state.selectedTemplateId,
        detectedImporters: state.detectedImporters,
      }),
    [
      accountId,
      headers,
      importProfile,
      localMapping,
      parsedRows,
      skippedRowIndexes,
      state.detectedImporters,
      state.selectedTemplateId,
      validAccountIds,
    ],
  );

  return {
    state,
    headers,
    accounts,
    data,
    keptData,
    skippedCount,
    rowIndexOf,
    rowNumberOf,
    // Mapping
    localMapping,
    displayMapping,
    importProfile,
    getActivityTypeLabel,
    getMappedValue,
    handleColumnMapping: handleColumnMappingWithAccountMatch,
    handleActivityTypeMapping,
    handleSymbolMapping,
    handleAccountIdMapping,
    headerFields,
    blockers,
    // Summary
    requiredFields,
    requiredFieldsMapped,
    mappedFieldsCount,
    totalFields,
    unusedHeaders,
    distinctSymbols,
    invalidSymbols,
    symbolsToMapCount,
    distinctSymbolRows,
    distinctActivityTypes,
    activitiesToMapCount,
    accountRows,
    distinctAccountRows,
    invalidAccounts,
    missingAccountRowsCount,
    accountsReady,
    accountsDescription,
    // Rows, and the desktop preview's filters
    previewRows,
    filterOptions,
    typeFilter,
    setTypeFilter,
    symbolFilter,
    setSymbolFilter,
    accountFilter,
    setAccountFilter,
    statusFilter,
    setStatusFilter,
    hasActiveFilters,
    clearFilters,
    includedRowsState,
    isRowIncluded,
    setRowIncluded,
    setHeaderRowsIncluded,
    updateSkippedRows,
    csvData,
    // Templates
    templates,
    effectiveSelectedTemplateId,
    importer,
    applyTemplate,
    templateName,
    changeTemplateName,
    templateError,
    isSavingTemplate: saveTemplateMutation.isPending,
    isDeletingTemplate: deleteTemplateMutation.isPending,
    handleSaveTemplate,
    handleSaveAsNewTemplate,
    handleDeleteTemplate,
  };
}

export type MappingStepModel = ReturnType<typeof useMappingStepModel>;
