import { useMutation } from "@tanstack/react-query";
import { Card, CardContent, CardHeader, CardTitle } from "@wealthfolio/ui/components/ui/card";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Alert, AlertDescription, AlertTitle } from "@wealthfolio/ui/components/ui/alert";
import { ProgressIndicator } from "@wealthfolio/ui/components/ui/progress-indicator";

import { useMemo, useCallback, useState } from "react";
import { useBackNavigation } from "@/pages/layouts/mobile-stack/use-mobile-stack";
import { useTranslation } from "react-i18next";

import {
  checkHoldingsImport,
  createAsset,
  importHoldingsCsv,
  saveAccountImportMapping,
  logger,
} from "@/adapters";
import { useAccounts } from "@/hooks/use-accounts";
import { useIsMobileViewport } from "@/hooks/use-platform";
import { useImportContext } from "../context";
import { PhoneStepBar } from "../components/phone-step-bar";
import {
  PhoneSummaryGroup,
  PhoneSummaryLead,
  PhoneSummaryRow,
} from "../components/phone-summary-rows";
import { setImportResult, setStep } from "../context/import-actions";
import { buildNewAssetFromDraft } from "../utils/asset-review-utils";
import {
  analyzeDateColumn,
  buildHoldingsRowResolutionMap,
  parseDateToYMD,
  parseHoldingsSnapshots,
  parseHoldingsSnapshotsForValidation,
} from "../utils/holdings-import-utils";
import { HoldingsFormat } from "./holdings-mapping-step";
import type { HoldingsSnapshotInput, ImportHoldingsCsvResult } from "@/lib/types";
import { ImportType } from "@/lib/types";
import { Spinner } from "@wealthfolio/ui";

interface PersistedSymbolResolution {
  symbol: string;
  exchangeMic?: string;
  quoteCcy?: string;
  instrumentType?: string;
  symbolName?: string;
  quoteMode?: "MARKET" | "MANUAL";
  providerId?: string;
  providerSymbol?: string;
}

function isSamePersistedResolution(
  left: PersistedSymbolResolution,
  right: PersistedSymbolResolution,
): boolean {
  return (
    left.symbol === right.symbol &&
    (left.exchangeMic ?? "") === (right.exchangeMic ?? "") &&
    (left.quoteCcy ?? "") === (right.quoteCcy ?? "") &&
    (left.instrumentType ?? "") === (right.instrumentType ?? "") &&
    (left.symbolName ?? "") === (right.symbolName ?? "") &&
    (left.quoteMode ?? "") === (right.quoteMode ?? "") &&
    (left.providerId ?? "") === (right.providerId ?? "") &&
    (left.providerSymbol ?? "") === (right.providerSymbol ?? "")
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Holdings Confirm Step Component
// ─────────────────────────────────────────────────────────────────────────────

export function HoldingsConfirmStep() {
  const { state, dispatch } = useImportContext();
  const {
    headers,
    parsedRows,
    mapping,
    parseConfig,
    accountId,
    draftActivities,
    pendingImportAssets,
    assetPreviewItems,
  } = state;
  const goBack = useBackNavigation();
  const { t } = useTranslation();
  const isPhone = useIsMobileViewport();
  const { accounts } = useAccounts({ filterActive: false });
  const accountName = accounts.find((account) => account.id === accountId)?.name;
  const [prepareError, setPrepareError] = useState<string | null>(null);
  const [isPreparingAssets, setIsPreparingAssets] = useState(false);

  const parseOptions = useMemo(
    () => ({
      dateFormat: parseConfig.dateFormat,
      decimalSeparator: parseConfig.decimalSeparator,
      thousandsSeparator: parseConfig.thousandsSeparator,
      defaultCurrency: parseConfig.defaultCurrency,
    }),
    [parseConfig],
  );

  // Merge asset-review resolutions back into the saved template, but only when a raw symbol
  // resolves consistently across all rows in this import. Flat templates cannot safely encode
  // multiple reviewed outcomes for the same raw CSV symbol.
  const enrichedMapping = useMemo(() => {
    const fieldMappings = (mapping?.fieldMappings || {}) as Record<string, string>;
    const symHeader = fieldMappings[HoldingsFormat.SYMBOL];
    const symIndex = symHeader ? headers.indexOf(symHeader) : -1;

    const mergedSymbolMappings = { ...(mapping?.symbolMappings || {}) };
    const mergedSymbolMeta: Record<
      string,
      {
        exchangeMic?: string;
        quoteCcy?: string;
        instrumentType?: string;
        symbolName?: string;
        quoteMode?: "MARKET" | "MANUAL";
        providerId?: string;
        providerSymbol?: string;
      }
    > = { ...(mapping?.symbolMappingMeta || {}) };
    const resolutionsByRawSymbol = new Map<string, PersistedSymbolResolution[]>();

    if (symIndex >= 0) {
      for (const draft of draftActivities) {
        const rawSym = draft.rawRow[symIndex]?.trim().toUpperCase();
        if (!rawSym || rawSym === "$CASH" || !draft.symbol) continue;

        const nextResolution: PersistedSymbolResolution = {
          symbol: draft.symbol,
          exchangeMic: draft.exchangeMic,
          quoteCcy: draft.quoteCcy,
          instrumentType: draft.instrumentType,
          symbolName: draft.symbolName,
          quoteMode:
            draft.quoteMode === "MARKET" || draft.quoteMode === "MANUAL"
              ? draft.quoteMode
              : undefined,
          providerId: draft.providerId,
          providerSymbol: draft.providerSymbol,
        };
        const existing = resolutionsByRawSymbol.get(rawSym) || [];
        if (!existing.some((entry) => isSamePersistedResolution(entry, nextResolution))) {
          existing.push(nextResolution);
        }
        resolutionsByRawSymbol.set(rawSym, existing);
      }
    }

    for (const [rawSym, resolutions] of resolutionsByRawSymbol.entries()) {
      if (resolutions.length !== 1) {
        delete mergedSymbolMappings[rawSym];
        delete mergedSymbolMeta[rawSym];
        continue;
      }

      const resolution = resolutions[0];
      if (resolution.symbol !== rawSym) {
        mergedSymbolMappings[rawSym] = resolution.symbol;
      } else {
        delete mergedSymbolMappings[rawSym];
      }

      if (
        resolution.exchangeMic ||
        resolution.quoteCcy ||
        resolution.instrumentType ||
        resolution.symbolName ||
        resolution.quoteMode ||
        resolution.providerId ||
        resolution.providerSymbol
      ) {
        mergedSymbolMeta[rawSym] = {
          exchangeMic: resolution.exchangeMic,
          quoteCcy: resolution.quoteCcy,
          instrumentType: resolution.instrumentType,
          symbolName: resolution.symbolName,
          quoteMode: resolution.quoteMode,
          providerId: resolution.providerId,
          providerSymbol: resolution.providerSymbol,
        };
      } else {
        delete mergedSymbolMeta[rawSym];
      }
    }

    return mapping
      ? {
          ...mapping,
          symbolMappings: mergedSymbolMappings,
          symbolMappingMeta: mergedSymbolMeta,
        }
      : mapping;
  }, [mapping, draftActivities, headers]);

  const buildSnapshots = useCallback(
    (createdAssetIdsByKey: Record<string, string> = {}) => {
      const fieldMappings = (enrichedMapping?.fieldMappings || {}) as Record<string, string>;
      const rowResolutions = buildHoldingsRowResolutionMap(draftActivities, createdAssetIdsByKey);

      return parseHoldingsSnapshots(
        headers,
        parsedRows,
        fieldMappings,
        parseOptions,
        enrichedMapping?.symbolMappings,
        enrichedMapping?.symbolMappingMeta,
        rowResolutions,
      );
    },
    [draftActivities, enrichedMapping, headers, parseOptions, parsedRows],
  );

  const buildValidationSnapshots = useCallback(
    (createdAssetIdsByKey: Record<string, string> = {}) => {
      const fieldMappings = (enrichedMapping?.fieldMappings || {}) as Record<string, string>;
      const rowResolutions = buildHoldingsRowResolutionMap(draftActivities, createdAssetIdsByKey);

      return parseHoldingsSnapshotsForValidation(
        headers,
        parsedRows,
        fieldMappings,
        parseOptions,
        enrichedMapping?.symbolMappings,
        enrichedMapping?.symbolMappingMeta,
        rowResolutions,
      );
    },
    [draftActivities, enrichedMapping, headers, parseOptions, parsedRows],
  );

  const snapshots = useMemo(() => buildSnapshots(), [buildSnapshots]);

  const persistCreatedAssets = useCallback(
    (assetIdByKey: Record<string, string>) => {
      const createdKeys = Object.keys(assetIdByKey);
      if (createdKeys.length === 0) return;

      const nextDrafts = draftActivities.map((draft) => {
        const resolvedAssetId =
          (draft.importAssetKey ? assetIdByKey[draft.importAssetKey] : undefined) ||
          (draft.assetCandidateKey ? assetIdByKey[draft.assetCandidateKey] : undefined);

        if (!resolvedAssetId) return draft;

        return {
          ...draft,
          assetId: resolvedAssetId,
          importAssetKey: undefined,
        };
      });

      dispatch({ type: "SET_VALIDATED_DRAFT_ACTIVITIES", payload: nextDrafts });
      dispatch({
        type: "SET_ASSET_PREVIEW_ITEMS",
        payload: assetPreviewItems.map((item) => {
          const assetId = assetIdByKey[item.key];
          if (!assetId) return item;

          return {
            ...item,
            status: "EXISTING_ASSET",
            resolutionSource: "created_on_import",
            assetId,
          };
        }),
      });

      for (const key of createdKeys) {
        dispatch({ type: "REMOVE_PENDING_IMPORT_ASSET", payload: key });
      }
    },
    [assetPreviewItems, dispatch, draftActivities],
  );

  const importMutation = useMutation<ImportHoldingsCsvResult, Error, HoldingsSnapshotInput[]>({
    mutationFn: async (snapshotsToImport) => {
      return await importHoldingsCsv(accountId, snapshotsToImport);
    },
    // Both end on the result, not the step after this one: Back may have moved the wizard
    onSuccess: async (result, snapshotsToImport) => {
      if (enrichedMapping && accountId) {
        try {
          await saveAccountImportMapping({
            ...enrichedMapping,
            accountId,
            importType: ImportType.HOLDINGS,
            parseConfig,
          });
        } catch (error) {
          logger.error("Error saving holdings import mapping:", error);
        }
      }

      dispatch(
        setImportResult({
          success: result.snapshotsFailed === 0,
          stats: {
            total: snapshotsToImport.length,
            imported: result.snapshotsImported,
            skipped: 0,
            duplicates: 0,
            errors: result.snapshotsFailed,
          },
          errorMessage: result.errors.length > 0 ? result.errors.join("; ") : undefined,
        }),
      );
      dispatch(setStep("result"));
    },
    onError: (error, snapshotsToImport) => {
      dispatch(
        setImportResult({
          success: false,
          stats: {
            total: snapshotsToImport.length,
            imported: 0,
            skipped: 0,
            duplicates: 0,
            errors: snapshotsToImport.length,
          },
          errorMessage: error.message,
        }),
      );
      dispatch(setStep("result"));
    },
  });
  const { mutate: mutateImport, isPending: isImportPending } = importMutation;

  const handleImport = useCallback(() => {
    void (async () => {
      setPrepareError(null);
      setIsPreparingAssets(true);

      const createdAssetIdsByKey: Record<string, string> = {};
      try {
        const validation = await checkHoldingsImport(accountId, buildValidationSnapshots());
        if (validation.validSnapshotDates.length === 0) {
          throw new Error(validation.validationErrors.join(" "));
        }
        const validSnapshotDates = new Set(validation.validSnapshotDates);
        const fieldMappings = (enrichedMapping?.fieldMappings || {}) as Record<string, string>;
        const dateHeader = fieldMappings[HoldingsFormat.DATE];
        const dateIndex = dateHeader ? headers.indexOf(dateHeader) : -1;
        // Same day/month order the snapshots were parsed with, or these dates
        // will not match the snapshot keys they are being checked against.
        const { order: dateOrder } = analyzeDateColumn(
          headers,
          parsedRows,
          fieldMappings,
          parseOptions.dateFormat,
        );
        const belongsToValidSnapshot = (rowIndex: number) => {
          if (dateIndex < 0 || rowIndex < 0) return false;
          const rawDate = parsedRows[rowIndex]?.[dateIndex] ?? "";
          const snapshotDate = parseDateToYMD(rawDate, parseOptions.dateFormat, dateOrder);
          return snapshotDate !== null && validSnapshotDates.has(snapshotDate);
        };
        const validAssetKeys = new Set(
          draftActivities
            .filter((draft) => belongsToValidSnapshot(draft.rowIndex))
            .flatMap((draft) =>
              [draft.importAssetKey, draft.assetCandidateKey].filter((key): key is string =>
                Boolean(key),
              ),
            ),
        );

        const pendingAssets = new Map<string, ReturnType<typeof buildNewAssetFromDraft>>();

        for (const pending of Object.values(pendingImportAssets)) {
          if (!validAssetKeys.has(pending.key)) continue;
          pendingAssets.set(pending.key, pending.draft);
        }

        for (const draft of draftActivities) {
          if (!belongsToValidSnapshot(draft.rowIndex)) continue;
          if (draft.assetId) continue;

          const key = draft.importAssetKey || draft.assetCandidateKey;
          if (!key || pendingAssets.has(key)) continue;

          const nextAsset = buildNewAssetFromDraft(draft);
          if (nextAsset) {
            pendingAssets.set(key, nextAsset);
          }
        }

        for (const [key, assetDraft] of pendingAssets.entries()) {
          if (!assetDraft) continue;

          const created = await createAsset(assetDraft);
          createdAssetIdsByKey[key] = created.id;
        }

        const snapshotsToImport = buildValidationSnapshots(createdAssetIdsByKey);
        persistCreatedAssets(createdAssetIdsByKey);
        mutateImport(snapshotsToImport);
      } catch (error) {
        persistCreatedAssets(createdAssetIdsByKey);
        setPrepareError(
          error instanceof Error
            ? error.message
            : t("activity:import.holdings.failedToPrepareAssets"),
        );
      } finally {
        setIsPreparingAssets(false);
      }
    })();
  }, [
    accountId,
    buildValidationSnapshots,
    draftActivities,
    enrichedMapping,
    headers,
    mutateImport,
    parseOptions.dateFormat,
    pendingImportAssets,
    persistCreatedAssets,
    parsedRows,
    t,
  ]);

  const handleCancel = useCallback(() => {
    goBack();
  }, [goBack]);

  const isImporting = isImportPending || isPreparingAssets;
  const loadingLabel = isPreparingAssets
    ? t("activity:import.holdings.preparingAssets")
    : t("activity:import.holdings.importing");
  const totalPositions = snapshots.reduce((sum, s) => sum + s.positions.length, 0);
  const totalCashEntries = snapshots.reduce(
    (sum, s) => sum + Object.keys(s.cashBalances).length,
    0,
  );

  const prepareErrorAlert = prepareError && (
    <Alert variant="destructive">
      <Icons.AlertCircle className="h-4 w-4" />
      <AlertTitle>{t("activity:import.holdings.prepareFailedTitle")}</AlertTitle>
      <AlertDescription>{prepareError}</AlertDescription>
    </Alert>
  );

  // Phones: one number, the counts as stacked rows, and Import in the sticky bar.
  if (isPhone) {
    return (
      <div className="flex flex-col gap-5">
        <PhoneSummaryLead
          value={snapshots.length}
          label={
            accountName
              ? t("activity:import.phone.confirm.snapshotsInto", {
                  count: snapshots.length,
                  account: accountName,
                })
              : t("activity:import.phone.confirm.snapshotsWillBeImported", {
                  count: snapshots.length,
                })
          }
          detail={
            snapshots.length > 0
              ? t("activity:import.holdings.dateRange", {
                  from: snapshots[snapshots.length - 1].date,
                  to: snapshots[0].date,
                })
              : undefined
          }
        />

        <Alert>
          <Icons.AlertTriangle className="h-4 w-4" />
          <AlertTitle>{t("activity:import.holdings.importantTitle")}</AlertTitle>
          <AlertDescription>{t("activity:import.holdings.importantDescription")}</AlertDescription>
        </Alert>

        <PhoneSummaryGroup>
          <PhoneSummaryRow label={t("activity:import.holdings.positions")} value={totalPositions} />
          <PhoneSummaryRow
            label={t("activity:import.holdings.cashBalances")}
            value={totalCashEntries}
          />
          <PhoneSummaryRow
            label={t("activity:import.holdings.csvRows")}
            value={parsedRows.length}
          />
        </PhoneSummaryGroup>

        {prepareErrorAlert}

        {/* As in the activity confirm: covers the header's Back, and Android's, until the write ends */}
        <ProgressIndicator isLoading={isImporting} open={isImporting} message={loadingLabel} />

        <PhoneStepBar
          primaryLabel={t("activity:import.holdings.importSnapshots", { count: snapshots.length })}
          onPrimary={handleImport}
          primaryDisabled={snapshots.length === 0}
          isLoading={isImporting}
          loadingLabel={loadingLabel}
        />
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-6">
      <Card>
        <CardHeader className="px-4 py-3">
          <CardTitle className="text-sm font-medium">
            {t("activity:import.holdings.confirmTitle")}
          </CardTitle>
        </CardHeader>
        <CardContent>
          <div className="space-y-4">
            <Alert>
              <Icons.AlertTriangle className="h-4 w-4" />
              <AlertTitle>{t("activity:import.holdings.importantTitle")}</AlertTitle>
              <AlertDescription>
                {t("activity:import.holdings.importantDescription")}
              </AlertDescription>
            </Alert>

            <div className="grid grid-cols-2 gap-4 sm:grid-cols-4">
              <div className="bg-muted/30 rounded-lg p-3 text-center">
                <div className="text-primary text-2xl font-bold">{snapshots.length}</div>
                <div className="text-muted-foreground text-xs">
                  {t("activity:import.holdings.snapshots")}
                </div>
              </div>
              <div className="bg-muted/30 rounded-lg p-3 text-center">
                <div className="text-2xl font-bold">{totalPositions}</div>
                <div className="text-muted-foreground text-xs">
                  {t("activity:import.holdings.positions")}
                </div>
              </div>
              <div className="bg-muted/30 rounded-lg p-3 text-center">
                <div className="text-2xl font-bold">{totalCashEntries}</div>
                <div className="text-muted-foreground text-xs">
                  {t("activity:import.holdings.cashBalances")}
                </div>
              </div>
              <div className="bg-muted/30 rounded-lg p-3 text-center">
                <div className="text-2xl font-bold">{parsedRows.length}</div>
                <div className="text-muted-foreground text-xs">
                  {t("activity:import.holdings.csvRows")}
                </div>
              </div>
            </div>

            {snapshots.length > 0 && (
              <div className="text-muted-foreground flex items-center justify-center gap-2 text-sm">
                <Icons.Calendar className="h-4 w-4" />
                <span>
                  {t("activity:import.holdings.dateRange", {
                    from: snapshots[snapshots.length - 1].date,
                    to: snapshots[0].date,
                  })}
                </span>
              </div>
            )}
          </div>
        </CardContent>
      </Card>

      {prepareErrorAlert}

      <div className="flex justify-end gap-3">
        <Button variant="outline" onClick={handleCancel} disabled={isImporting}>
          {t("activity:import.holdings.cancel")}
        </Button>
        <Button onClick={handleImport} disabled={isImporting || snapshots.length === 0}>
          {isImporting ? (
            <>
              <Spinner className="me-2 h-4 w-4" />
              {isPreparingAssets
                ? t("activity:import.holdings.preparingAssets")
                : t("activity:import.holdings.importing")}
            </>
          ) : (
            <>
              <Icons.Upload className="me-2 h-4 w-4" />
              {t("activity:import.holdings.importSnapshots", { count: snapshots.length })}
            </>
          )}
        </Button>
      </div>
    </div>
  );
}

export default HoldingsConfirmStep;
