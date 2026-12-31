import { isValuationComplete } from "@/lib/valuation";
import { TopMoversCard, ConcentrationCard } from "./holdings-highlight-cards";
import { HoldingsDonutCard } from "./holdings-donut-card";
import { useAccounts } from "@/hooks/use-accounts";
import { useCurrentValuation } from "@/hooks/use-current-account-valuations";
import { useHoldings } from "@/hooks/use-holdings";
import { HoldingsScopeNotice } from "@/components/holdings-scope-notice";
import { usePortfolioAllocations } from "@/hooks/use-portfolio-allocations";
import { usePortfolios } from "@/hooks/use-portfolios";
import { isAlternativeAssetKind } from "@/lib/constants";
import { useSettingsContext } from "@/lib/settings-provider";
import type { AccountScope, AllocationTarget, TaxonomyAllocation } from "@/lib/types";
import { OverviewTab } from "@/pages/allocation-targets/components/overview-tab";
import { AllocationWorksheetTab } from "@/pages/allocation-targets/components/allocation-worksheet-tab";
import {
  TargetDetailHeader,
  TargetToolbarActions,
} from "@/pages/allocation-targets/components/target-detail-header";
import {
  accountScopeFromTarget,
  accountScopeKey,
  filterTargetsByScope,
} from "@/pages/allocation-targets/components/target-scope";
import { TargetsTab } from "@/pages/allocation-targets/components/targets-tab";
import { UnsavedTargetChangesDialog } from "@/pages/allocation-targets/components/unsaved-target-changes-dialog";
import { useAllocationTargetDrift } from "@/pages/allocation-targets/hooks/use-allocation-target-drift";
import { useAllocationTargets } from "@/pages/allocation-targets/hooks/use-allocation-targets";
import { AllocationDetailSheet } from "@/pages/holdings/components/allocation-detail-sheet";
import {
  filterHoldingsByType,
  toHoldingTypeFilter,
} from "@/pages/holdings/components/holdings-type-filter";
import {
  Button,
  Icons,
  Skeleton,
  Empty,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
  EmptyDescription,
  EmptyContent,
} from "@wealthfolio/ui";
import { PortfolioComposition } from "@/pages/holdings/components/composition-chart";
import { DrillableAccountChart } from "@/pages/holdings/components/drillable-account-chart";
import { DrillableDonutChart } from "@/pages/holdings/components/drillable-donut-chart";
import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { usePersistentState } from "@/hooks/use-persistent-state";
import { useTranslation } from "react-i18next";
import {
  computeValueStrip,
  isValueStripUnavailable,
  valueStripFromCurrentSummary,
} from "./allocation-derivations";
import { PortfolioExplorer } from "./portfolio-explorer";
import { TargetRailsCard } from "./target-rails-card";
import { ValueWidget } from "./value-strip";
import { InsightsDashboard } from "./insights-dashboard";

interface OverviewPageProps {
  filter?: AccountScope;
  /** Holding type keys to show, as the Holdings type filter uses them; empty shows every type. */
  selectedTypes?: string[];
  onFilterChange?: (filter: AccountScope) => void;
  onToolbarActionsChange?: (actions: ReactNode | null) => void;
  onCustomizeActionChange?: (action: ReactNode | null) => void;
}

type WorkspaceView = "current" | "details" | "targets" | "worksheet";
type TargetEditorMode = "create" | "edit";

const SELECTED_TARGETS_STORAGE_KEY = "insights-selected-targets";

const NO_SELECTED_TYPES: string[] = [];

export function OverviewPage({
  filter: filterProp,
  selectedTypes = NO_SELECTED_TYPES,
  onFilterChange,
  onToolbarActionsChange,
  onCustomizeActionChange,
}: OverviewPageProps) {
  const { t } = useTranslation();
  const { settings } = useSettingsContext();
  const baseCurrency = settings?.baseCurrency ?? "USD";

  const accountFilter: AccountScope = useMemo(() => filterProp ?? { type: "all" }, [filterProp]);
  const selectedAccountScopeKey = accountScopeKey(accountFilter);

  const holdingsQuery = useHoldings(accountFilter);
  const { holdings, dataUpdatedAt: holdingsUpdatedAt, isLoading: holdingsLoading } = holdingsQuery;
  const { currentValuation, isLoading: currentValuationLoading } = useCurrentValuation(
    accountFilter,
    { includeAccounts: true },
  );
  const holdingTypeFilter = useMemo(() => toHoldingTypeFilter(selectedTypes), [selectedTypes]);
  const { allocations, isLoading: allocationsLoading } = usePortfolioAllocations(accountFilter, {
    holdingTypes: holdingTypeFilter,
  });
  const { accounts } = useAccounts();
  const { data: portfolios = [] } = usePortfolios();
  const { targets, isLoading: targetsLoading } = useAllocationTargets();

  const [selectedTargetIds, setSelectedTargetIds] = usePersistentState<Record<string, string>>(
    SELECTED_TARGETS_STORAGE_KEY,
    {},
  );
  const storedTargetId = selectedTargetIds?.[selectedAccountScopeKey];
  const selectedTargetId = typeof storedTargetId === "string" ? storedTargetId : null;
  const setSelectedTargetId = useCallback(
    (targetId: string, scopeKey = selectedAccountScopeKey) => {
      setSelectedTargetIds((current) => ({
        ...(current && typeof current === "object" && !Array.isArray(current) ? current : {}),
        [scopeKey]: targetId,
      }));
    },
    [selectedAccountScopeKey, setSelectedTargetIds],
  );
  const [workspaceView, setWorkspaceView] = useState<WorkspaceView>("current");
  const [targetEditorMode, setTargetEditorMode] = useState<TargetEditorMode>("edit");
  const [targetEditorDirty, setTargetEditorDirty] = useState(false);
  const [pendingWorkspaceView, setPendingWorkspaceView] = useState<WorkspaceView | null>(null);
  const [pendingTargetId, setPendingTargetId] = useState<string | null>(null);

  const scopedTargets = useMemo(
    () => filterTargetsByScope(targets, accountFilter),
    [targets, accountFilter],
  );
  const scopedLiveTargets = useMemo(() => {
    const live = scopedTargets.filter((target) => !target.archivedAt);
    const selected = live.find((target) => target.id === selectedTargetId);
    return selected ? [selected, ...live.filter((target) => target.id !== selected.id)] : live;
  }, [scopedTargets, selectedTargetId]);
  const isCreatingTarget = workspaceView === "targets" && targetEditorMode === "create";
  const effectiveTargetId =
    !isCreatingTarget &&
    selectedTargetId &&
    scopedLiveTargets.some((p) => p.id === selectedTargetId)
      ? selectedTargetId
      : !isCreatingTarget
        ? (scopedLiveTargets[0]?.id ?? null)
        : null;
  const effectiveTarget = targets.find((p) => p.id === effectiveTargetId) ?? null;
  const targetEditorAccountScope = isCreatingTarget
    ? accountFilter
    : (accountScopeFromTarget(effectiveTarget) ?? accountFilter);

  const {
    driftReport,
    dataUpdatedAt: driftUpdatedAt,
    isLoading: driftLoading,
  } = useAllocationTargetDrift(effectiveTargetId, accountFilter, {
    includeHoldings: workspaceView === "details" || workspaceView === "worksheet",
  });

  const isLoading = holdingsLoading || allocationsLoading || currentValuationLoading;
  const targetLoading = targetsLoading || driftLoading;

  const filteredAccountIds = useMemo(() => {
    if (accountFilter.type === "account") return [accountFilter.accountId];
    if (accountFilter.type === "accounts") return accountFilter.accountIds;
    if (accountFilter.type === "portfolio") {
      return portfolios.find((p) => p.id === accountFilter.portfolioId)?.accountIds ?? [];
    }
    return undefined; // "all" → every account
  }, [accountFilter, portfolios]);

  // Investments and cash only. Type-filtered allocations leave alternative assets out too, so the
  // filtered widgets and the Breakdown currency view all read these holdings.
  const portfolioHoldings = useMemo(
    () =>
      filterHoldingsByType(holdings ?? [], selectedTypes).filter((h) => {
        if (h.assetKind && isAlternativeAssetKind(h.assetKind)) return false;
        return true;
      }),
    [holdings, selectedTypes],
  );

  const nonCashHoldings = useMemo(
    () => portfolioHoldings.filter((h) => h.holdingType?.toLowerCase() !== "cash"),
    [portfolioHoldings],
  );
  const worksheetSourceVersion = `${holdingsUpdatedAt}:${driftUpdatedAt}:${effectiveTarget?.updatedAt ?? ""}`;

  const valueStrip = useMemo(() => {
    // The valuation summary covers every holding, so a type filter sums the filtered holdings,
    // and counts only the accounts that hold them.
    if (holdingTypeFilter || !currentValuation?.summary) {
      return computeValueStrip(portfolioHoldings, accounts);
    }
    return valueStripFromCurrentSummary(currentValuation.summary, portfolioHoldings);
  }, [holdingTypeFilter, currentValuation?.summary, portfolioHoldings, accounts]);
  // Per-account values cover every holding, and aggregated holdings don't split by account, so
  // the account views can't follow a type filter.
  const accountsUnavailableMessage = holdingTypeFilter
    ? t("insights:insights.explorer.accounts_not_type_filtered")
    : undefined;
  const valueStripUnavailable = isValueStripUnavailable({
    summaryStatus: currentValuation?.summary.valueStatus,
    isTypeFiltered: holdingTypeFilter !== undefined,
    isHoldingsResponseComplete: holdingsQuery.isComplete,
    holdings: portfolioHoldings,
  });

  // Detail sheet
  const [isSheetOpen, setIsSheetOpen] = useState(false);
  const [selectedAllocation, setSelectedAllocation] = useState<TaxonomyAllocation | undefined>();
  const [initialCategoryId, setInitialCategoryId] = useState<string | null>(null);
  // The sheet keeps the allocation it opened with, so close it when the type selection changes
  // (another tab can change the saved selection while it is open).
  const sheetTypesKey = selectedTypes.join(",");
  const [openedWithTypesKey, setOpenedWithTypesKey] = useState(sheetTypesKey);
  if (openedWithTypesKey !== sheetTypesKey) {
    setOpenedWithTypesKey(sheetTypesKey);
    setIsSheetOpen(false);
  }

  function openAllocationSheet(allocation: TaxonomyAllocation | undefined, categoryId?: string) {
    if (!allocation) return;
    setSelectedAllocation(allocation);
    setInitialCategoryId(categoryId ?? null);
    setIsSheetOpen(true);
  }

  const startCreateTarget = useCallback(() => {
    setTargetEditorMode("create");
    setWorkspaceView("targets");
  }, []);

  const handleCreateTarget = useCallback(() => {
    if (targetEditorDirty) {
      setPendingTargetId(null);
      setPendingWorkspaceView("targets");
      return;
    }
    startCreateTarget();
  }, [startCreateTarget, targetEditorDirty]);

  const handleEditTarget = useCallback(() => {
    setTargetEditorMode("edit");
    setWorkspaceView("targets");
  }, []);

  const requestTargetChange = useCallback(
    (targetId: string) => {
      if (targetEditorDirty) {
        setPendingTargetId(targetId);
        return;
      }
      setTargetEditorMode("edit");
      setSelectedTargetId(targetId);
    },
    [targetEditorDirty, setSelectedTargetId],
  );

  function backTo(view: WorkspaceView) {
    if (targetEditorDirty) {
      setPendingWorkspaceView(view);
      return;
    }
    setTargetEditorDirty(false);
    setWorkspaceView(view);
  }

  function discardTargetChanges() {
    setTargetEditorDirty(false);
    if (pendingTargetId) {
      setTargetEditorMode("edit");
      setSelectedTargetId(pendingTargetId);
      setPendingTargetId(null);
      setPendingWorkspaceView(null);
      return;
    }
    if (!pendingWorkspaceView) return;
    if (pendingWorkspaceView === "targets") {
      startCreateTarget();
    } else {
      setWorkspaceView(pendingWorkspaceView);
    }
    setPendingWorkspaceView(null);
  }

  function handleTargetEditorCancel() {
    const fallbackTargetId =
      selectedTargetId && scopedLiveTargets.some((target) => target.id === selectedTargetId)
        ? selectedTargetId
        : (scopedLiveTargets[0]?.id ?? null);
    setTargetEditorDirty(false);
    setTargetEditorMode("edit");
    setWorkspaceView(fallbackTargetId ? "details" : "current");
  }

  function handleTargetEditorSaved(target: AllocationTarget) {
    const savedScope = accountScopeFromTarget(target);
    if (savedScope && accountScopeKey(savedScope) !== selectedAccountScopeKey) {
      onFilterChange?.(savedScope);
    }
    setTargetEditorDirty(false);
    setTargetEditorMode("edit");
    setSelectedTargetId(
      target.id,
      savedScope ? accountScopeKey(savedScope) : selectedAccountScopeKey,
    );
    setWorkspaceView("details");
  }

  const toolbarActions = useMemo(() => {
    if (workspaceView === "current") return null;

    return (
      <TargetToolbarActions
        targets={scopedLiveTargets}
        selectedTargetId={effectiveTargetId}
        target={effectiveTarget}
        onTargetChange={requestTargetChange}
        onCreateTarget={handleCreateTarget}
        onEditTarget={workspaceView === "details" ? handleEditTarget : undefined}
      />
    );
  }, [
    effectiveTarget,
    effectiveTargetId,
    handleCreateTarget,
    handleEditTarget,
    requestTargetChange,
    scopedLiveTargets,
    workspaceView,
  ]);

  useEffect(() => {
    onToolbarActionsChange?.(toolbarActions);
    return () => onToolbarActionsChange?.(null);
  }, [onToolbarActionsChange, toolbarActions]);

  if (workspaceView === "targets") {
    return (
      <>
        <div>
          <div className="mb-5 flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
            <div className="flex flex-wrap items-center gap-3">
              <Button
                variant="ghost"
                size="sm"
                className="-ms-2"
                onClick={() => backTo(effectiveTargetId ? "details" : "current")}
              >
                <Icons.ArrowLeft className="me-1.5 h-4 w-4 rtl:rotate-180" />
                {t("insights:insights.back_to_allocation")}
              </Button>
              <span className="bg-border hidden h-5 w-px sm:block" />
              <h2 className="text-foreground text-base font-semibold">
                {t("insights:insights.target_allocation")}
              </h2>
            </div>
          </div>
          {targetsLoading ? (
            <div className="space-y-4">
              <Skeleton className="h-40 w-full" />
              <Skeleton className="h-32 w-full" />
            </div>
          ) : (
            <TargetsTab
              targets={scopedLiveTargets}
              selectedTargetId={effectiveTargetId}
              onTargetChange={(targetId) => {
                setTargetEditorMode("edit");
                setSelectedTargetId(targetId);
              }}
              editorMode={targetEditorMode}
              accountScope={targetEditorAccountScope}
              onAccountScopeChange={onFilterChange}
              onUnsavedChange={setTargetEditorDirty}
              onCancel={handleTargetEditorCancel}
              onSaved={handleTargetEditorSaved}
              actionsPlacement="page-header"
            />
          )}
        </div>
        <UnsavedTargetChangesDialog
          open={pendingWorkspaceView !== null || pendingTargetId !== null}
          onOpenChange={(open) => {
            if (!open) {
              setPendingWorkspaceView(null);
              setPendingTargetId(null);
            }
          }}
          onDiscard={discardTargetChanges}
        />
      </>
    );
  }

  if (workspaceView === "worksheet") {
    return (
      <AllocationWorksheetTab
        backAction={
          <Button
            variant="ghost"
            size="sm"
            className="-ms-2 shrink-0"
            onClick={() => backTo("details")}
          >
            <Icons.ArrowLeft className="me-1.5 h-4 w-4 rtl:rotate-180" />
            {t("insights:insights.back_to_overview")}
          </Button>
        }
        heading={
          <h2 className="text-foreground min-w-0 text-base font-semibold">
            {t("allocation:worksheet.title")}
          </h2>
        }
        profile={effectiveTarget ?? null}
        driftReport={driftReport ?? null}
        accountScope={accountFilter}
        sourceVersion={worksheetSourceVersion}
        isSourceLoading={holdingsLoading || driftLoading || !driftReport}
      />
    );
  }

  if (workspaceView === "details") {
    return (
      <div>
        <TargetDetailHeader
          targets={scopedLiveTargets}
          selectedTargetId={effectiveTargetId}
          target={effectiveTarget}
          onBack={() => backTo("current")}
          onTargetChange={requestTargetChange}
          onCreateTarget={handleCreateTarget}
          onEditTarget={handleEditTarget}
          showActions={false}
        />
        {driftReport ? (
          <OverviewTab
            report={driftReport}
            taxonomyId={effectiveTarget?.taxonomyId ?? "asset_classes"}
            targetName={effectiveTarget?.name}
            target={effectiveTarget}
            onWorksheetClick={() => setWorkspaceView("worksheet")}
          />
        ) : targetLoading ? (
          <div className="space-y-5">
            <div className="grid grid-cols-1 gap-5 md:grid-cols-2">
              <Skeleton className="h-64 w-full" />
              <Skeleton className="h-64 w-full" />
            </div>
            <Skeleton className="h-48 w-full" />
          </div>
        ) : (
          <Empty>
            <EmptyHeader>
              <EmptyMedia variant="icon">
                {<Icons.Target className="text-muted-foreground size-10" />}
              </EmptyMedia>
              <EmptyTitle>{t("insights:insights.no_target_selected")}</EmptyTitle>
              <EmptyDescription>
                {t("insights:insights.no_target_selected_description")}
              </EmptyDescription>
            </EmptyHeader>
            <EmptyContent>
              <Button size="sm" onClick={handleCreateTarget}>
                {t("insights:insights.set_target_allocation")}
              </Button>
            </EmptyContent>
          </Empty>
        )}
      </div>
    );
  }

  return (
    <>
      <InsightsDashboard
        loading={isLoading || (driftLoading && !driftReport)}
        onCustomizeActionChange={onCustomizeActionChange}
        widgets={{
          value: (
            <ValueWidget
              metric="value"
              data={valueStrip}
              isUnavailable={valueStripUnavailable}
              currency={baseCurrency}
              isLoading={isLoading}
            />
          ),
          cash: (
            <ValueWidget
              metric="cash"
              data={valueStrip}
              isUnavailable={valueStripUnavailable}
              currency={baseCurrency}
              isLoading={isLoading}
            />
          ),
          invested: (
            <ValueWidget
              metric="invested"
              data={valueStrip}
              isUnavailable={valueStripUnavailable}
              currency={baseCurrency}
              isLoading={isLoading}
            />
          ),
          bookCost: (
            <ValueWidget
              metric="bookCost"
              data={valueStrip}
              isUnavailable={valueStripUnavailable}
              currency={baseCurrency}
              isLoading={isLoading}
            />
          ),
          pnl: (
            <ValueWidget
              metric="pnl"
              data={valueStrip}
              isUnavailable={valueStripUnavailable}
              currency={baseCurrency}
              isLoading={isLoading}
            />
          ),
          accounts: (
            <DrillableAccountChart
              isLoading={isLoading}
              isUnavailable={!isValuationComplete(currentValuation?.summary.valueStatus)}
              unavailableMessage={accountsUnavailableMessage}
              accountIds={filteredAccountIds}
              accountValuations={currentValuation?.accounts}
            />
          ),
          classes: (
            <DrillableDonutChart
              title={t("insights:insights.chart_classes")}
              allocation={allocations?.assetClasses}
              baseCurrency={baseCurrency}
              isLoading={isLoading}
              onCategoryClick={(categoryId) =>
                openAllocationSheet(allocations?.assetClasses, categoryId)
              }
              onCardClick={() => openAllocationSheet(allocations?.assetClasses)}
            />
          ),
          regions: (
            <DrillableDonutChart
              title={t("insights:insights.chart_regions")}
              allocation={allocations?.regions}
              baseCurrency={baseCurrency}
              isLoading={isLoading}
              onCategoryClick={(categoryId) =>
                openAllocationSheet(allocations?.regions, categoryId)
              }
              onCardClick={() => openAllocationSheet(allocations?.regions)}
            />
          ),
          sectors: (
            <DrillableDonutChart
              title={t("insights:insights.chart_sectors")}
              allocation={allocations?.sectors}
              baseCurrency={baseCurrency}
              isLoading={isLoading}
              onCategoryClick={(categoryId) =>
                openAllocationSheet(allocations?.sectors, categoryId)
              }
              onCardClick={() => openAllocationSheet(allocations?.sectors)}
            />
          ),
          composition:
            holdingsQuery.isComplete || holdingsLoading ? (
              <PortfolioComposition holdings={nonCashHoldings} isLoading={isLoading} />
            ) : (
              <HoldingsScopeNotice {...holdingsQuery} />
            ),
          targets: (
            <TargetRailsCard
              targets={scopedLiveTargets}
              selectedTargetId={effectiveTargetId}
              onTargetChange={requestTargetChange}
              driftReport={driftReport}
              isLoading={driftLoading && !driftReport}
              onCreateTarget={handleCreateTarget}
              onViewDetails={() => setWorkspaceView("details")}
            />
          ),
          movers:
            !holdingsQuery.isComplete && !holdingsLoading ? (
              <HoldingsScopeNotice {...holdingsQuery} />
            ) : (
              <TopMoversCard
                holdings={portfolioHoldings}
                currency={baseCurrency}
                isLoading={isLoading}
              />
            ),
          concentration:
            !holdingsQuery.isComplete && !holdingsLoading ? (
              <HoldingsScopeNotice {...holdingsQuery} />
            ) : (
              <ConcentrationCard
                holdings={portfolioHoldings}
                currency={baseCurrency}
                isLoading={isLoading}
              />
            ),
          holdings:
            !holdingsQuery.isComplete && !holdingsLoading ? (
              <HoldingsScopeNotice {...holdingsQuery} />
            ) : (
              <HoldingsDonutCard
                holdings={portfolioHoldings}
                currency={baseCurrency}
                isLoading={isLoading}
              />
            ),
          breakdown:
            !holdingsQuery.isComplete && !holdingsLoading ? (
              <HoldingsScopeNotice {...holdingsQuery} />
            ) : (
              <PortfolioExplorer
                allocations={allocations}
                holdings={holdingTypeFilter ? portfolioHoldings : (holdings ?? [])}
                accounts={accounts}
                accountIds={filteredAccountIds}
                accountValuations={currentValuation?.accounts}
                accountsUnavailableMessage={accountsUnavailableMessage}
                currency={baseCurrency}
                isLoading={isLoading}
                onOpenAllocation={openAllocationSheet}
              />
            ),
        }}
      />

      <AllocationDetailSheet
        isOpen={isSheetOpen}
        onOpenChange={setIsSheetOpen}
        allocation={selectedAllocation}
        accountFilter={accountFilter}
        holdingTypes={holdingTypeFilter}
        baseCurrency={baseCurrency}
        initialCategoryId={initialCategoryId}
      />
    </>
  );
}

export default OverviewPage;
