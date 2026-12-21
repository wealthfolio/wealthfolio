import { FacetedFilter } from "@wealthfolio/ui";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { CardContent } from "@wealthfolio/ui/components/ui/card";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Input } from "@wealthfolio/ui/components/ui/input";
import { Label } from "@wealthfolio/ui/components/ui/label";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@wealthfolio/ui/components/ui/tabs";
import { useTranslation } from "react-i18next";

import { useIsMobileViewport } from "@/hooks/use-platform";
import { ImportFormat } from "@/lib/constants";
import { CSVFileViewer } from "../components/csv-file-viewer";
import { ImportAlert } from "../components/import-alert";
import { ImporterMappingPanel } from "../components/importer-mapping-panel";
import { MappingTable } from "../components/mapping-table";
import { TemplatePicker } from "../components/template-picker";
import { useMappingStepModel, type MappingStepModel } from "../hooks/use-mapping-step-model";
import { isDefaultActivityTemplateId } from "../utils/default-activity-template";
import { MappingStepPhone } from "./mapping-step-phone";

export function MappingStepUnified() {
  const model = useMappingStepModel();
  const { t } = useTranslation();
  // Phones list the fields to map; wider screens keep the mapping table
  const isPhone = useIsMobileViewport();
  const { state, data, importer, templates, applyTemplate, localMapping, accounts } = model;

  if (!data || data.length === 0) {
    return (
      <ImportAlert
        variant="destructive"
        title={t("activity:import.mapping.noCsvTitle")}
        description={t("activity:import.mapping.noCsvDescription")}
        icon={Icons.AlertCircle}
        className="shrink-0"
      />
    );
  }

  if (importer && state.selectedTemplateId) {
    return (
      <ImporterMappingPanel
        templates={templates}
        selectedTemplateId={state.selectedTemplateId}
        onSelectTemplate={(id) => void applyTemplate(id)}
        importerName={
          templates.find((template) => template.id === state.selectedTemplateId)?.name ?? importer
        }
        recognized={state.detectedImporters.includes(importer)}
        readsAccounts={Boolean(localMapping.fieldMappings[ImportFormat.ACCOUNT])}
        statementAccounts={model.distinctAccountRows.map(({ accountId, count, mappedAccount }) => ({
          reference: accountId,
          count,
          mappedAccountId: mappedAccount,
        }))}
        accounts={accounts}
        onAccountChange={model.handleAccountIdMapping}
        unassignedRowsCount={model.missingAccountRowsCount}
      />
    );
  }

  return isPhone ? <MappingStepPhone model={model} /> : <MappingStepDesktop model={model} />;
}

function MappingStepDesktop({ model }: { model: MappingStepModel }) {
  const { t, i18n } = useTranslation();
  const {
    state,
    headers,
    data,
    keptData,
    skippedCount,
    accounts,
    templates,
    effectiveSelectedTemplateId,
    applyTemplate,
    templateName,
    changeTemplateName,
    templateError,
    isSavingTemplate,
    isDeletingTemplate,
    handleSaveTemplate,
    handleSaveAsNewTemplate,
    handleDeleteTemplate,
    requiredFieldsMapped,
    mappedFieldsCount,
    totalFields,
    activitiesToMapCount,
    distinctActivityTypes,
    importProfile,
    symbolsToMapCount,
    distinctSymbols,
    accountsReady,
    accountsDescription,
    missingAccountRowsCount,
    localMapping,
    unusedHeaders,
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
    displayMapping,
    previewRows,
    rowNumberOf,
    isRowIncluded,
    setRowIncluded,
    includedRowsState,
    setHeaderRowsIncluded,
    handleColumnMapping,
    handleActivityTypeMapping,
    handleSymbolMapping,
    handleAccountIdMapping,
    getMappedValue,
    invalidSymbols,
    invalidAccounts,
    getActivityTypeLabel,
    csvData,
  } = model;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="bg-muted/20 mb-4 rounded-lg border p-4">
        <div className="grid gap-4 lg:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto]">
          <div className="space-y-1.5">
            <Label>{t("activity:import.template.label")}</Label>
            <TemplatePicker
              templates={templates}
              selectedTemplateId={effectiveSelectedTemplateId}
              onSelect={(id) => void applyTemplate(id)}
            />
          </div>

          <div className="space-y-1.5">
            <Label htmlFor="import-template-name">{t("activity:import.template.name")}</Label>
            <Input
              id="import-template-name"
              value={templateName}
              onChange={(event) => changeTemplateName(event.target.value)}
              placeholder={t("activity:import.template.namePlaceholder")}
            />
          </div>

          <div className="flex flex-wrap items-end gap-2">
            <Button
              onClick={() => handleSaveTemplate()}
              disabled={isSavingTemplate || templateName.trim() === ""}
            >
              {isSavingTemplate
                ? t("activity:import.template.saving")
                : state.selectedTemplateId &&
                    !isDefaultActivityTemplateId(state.selectedTemplateId) &&
                    state.selectedTemplateScope === "USER"
                  ? t("activity:import.template.update")
                  : t("activity:import.template.save")}
            </Button>
            {state.selectedTemplateId && state.selectedTemplateScope === "USER" && (
              <>
                <Button
                  variant="outline"
                  onClick={() => handleSaveAsNewTemplate()}
                  disabled={isSavingTemplate || templateName.trim() === ""}
                >
                  {t("activity:import.template.saveAsNew")}
                </Button>
                <Button
                  variant="ghost"
                  onClick={handleDeleteTemplate}
                  disabled={isDeletingTemplate}
                >
                  {t("activity:import.template.delete")}
                </Button>
              </>
            )}
          </div>
        </div>

        {templateError && (
          <ImportAlert
            variant="destructive"
            size="sm"
            title={t("activity:import.template.errorTitle")}
            description={templateError}
            className="mt-3 mb-0"
          />
        )}
      </div>

      {/* Summary Cards */}
      <div className="mb-4 grid shrink-0 grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-4">
        <ImportAlert
          variant={requiredFieldsMapped ? "success" : "destructive"}
          size="sm"
          title={t("activity:import.mapping.fields")}
          description={t("activity:import.mapping.mappedCount", {
            mapped: mappedFieldsCount,
            total: totalFields,
          })}
          icon={Icons.ListChecks}
          className="mb-0"
          rightIcon={requiredFieldsMapped ? Icons.CheckCircle : Icons.AlertCircle}
        />

        <ImportAlert
          variant={activitiesToMapCount === 0 ? "success" : "destructive"}
          size="sm"
          title={t("activity:import.mapping.activities")}
          description={t("activity:import.mapping.mappedCount", {
            mapped: distinctActivityTypes.length - activitiesToMapCount,
            total: distinctActivityTypes.length,
          })}
          icon={Icons.Activity}
          className="mb-0"
          rightIcon={activitiesToMapCount === 0 ? Icons.CheckCircle : Icons.AlertCircle}
        />

        {importProfile.assetResolutionEnabled && (
          <ImportAlert
            variant={symbolsToMapCount === 0 ? "success" : "destructive"}
            size="sm"
            title={t("activity:import.mapping.symbols")}
            description={t("activity:import.mapping.mappedCount", {
              mapped: distinctSymbols.length - symbolsToMapCount,
              total: distinctSymbols.length,
            })}
            icon={Icons.Tag}
            className="mb-0"
            rightIcon={symbolsToMapCount === 0 ? Icons.CheckCircle : Icons.AlertCircle}
          />
        )}

        <ImportAlert
          variant={accountsReady ? "success" : "destructive"}
          size="sm"
          title={t("activity:import.mapping.accounts")}
          description={accountsDescription}
          icon={Icons.Wallet}
          className="mb-0"
          rightIcon={accountsReady ? Icons.CheckCircle : Icons.AlertCircle}
        />
      </div>

      {!accountsReady &&
        (missingAccountRowsCount > 0 || !localMapping.fieldMappings[ImportFormat.ACCOUNT]) && (
          <ImportAlert
            variant="destructive"
            size="sm"
            title={t("activity:import.mapping.accountAssignmentRequired")}
            description={
              missingAccountRowsCount > 0
                ? t("activity:import.mapping.accountAssignmentBlankRows", {
                    count: missingAccountRowsCount,
                  })
                : t("activity:import.mapping.accountAssignmentDefault")
            }
            className="shrink-0"
          />
        )}

      {data.length > 0 && keptData.length === 0 && (
        <ImportAlert
          variant="destructive"
          size="sm"
          title={t("activity:import.mapping.allRowsSkipped")}
          description={t("activity:import.mapping.allRowsSkippedDescription")}
          className="shrink-0"
        />
      )}

      {unusedHeaders.length > 0 && (
        <ImportAlert
          variant="info"
          size="sm"
          title={t("activity:import.mapping.unusedColumns", {
            count: unusedHeaders.length,
            total: headers.length,
          })}
          // Each name keeps its own direction, so "Reference!" stays whole in Arabic
          description={new Intl.ListFormat(i18n.language)
            .formatToParts(unusedHeaders.map((header) => header || "-"))
            .map((part, index) =>
              part.type === "element" ? <bdi key={index}>{part.value}</bdi> : part.value,
            )}
          className="shrink-0"
        />
      )}

      {/* Mapping Editor with Preview Toggle */}
      <div className="flex min-h-80 flex-1 flex-col overflow-hidden">
        <Tabs defaultValue="preview" className="flex min-h-0 flex-1 flex-col">
          <div className="py-2">
            <div className="flex items-center justify-between">
              <div className="text-muted-foreground hidden px-3 text-sm md:block">
                {t("activity:import.mapping.totalRows", { count: data.length })}
                {skippedCount > 0 &&
                  ` · ${t("activity:import.mapping.skippedCount", { count: skippedCount })}`}
              </div>
              <TabsList className="bg-secondary flex space-x-1 rounded-full p-1">
                <TabsTrigger
                  className="data-active:bg-primary data-active:text-primary data-active:hover:bg-primary/90 h-8 rounded-full px-2 text-sm"
                  value="preview"
                >
                  {importProfile.kind === "transaction"
                    ? t("activity:import.mapping.transactionPreview")
                    : t("activity:import.mapping.activityPreview")}
                </TabsTrigger>
                <TabsTrigger
                  className="data-active:bg-primary data-active:text-primary data-active:hover:bg-primary/90 h-8 rounded-full px-2 text-sm"
                  value="raw"
                >
                  {t("activity:import.mapping.filePreview")}
                </TabsTrigger>
              </TabsList>
            </div>
          </div>

          <CardContent className="flex flex-1 flex-col overflow-y-auto p-0">
            <TabsContent value="preview" className="m-0 flex min-h-0 flex-1 flex-col border-0 p-0">
              <div className="flex shrink-0 flex-wrap items-center gap-2 pb-2">
                {filterOptions.types.length > 0 && (
                  <FacetedFilter
                    title={t("activity:import.review.filterType")}
                    options={filterOptions.types}
                    selectedValues={typeFilter}
                    onFilterChange={setTypeFilter}
                  />
                )}
                {filterOptions.symbols.length > 0 && (
                  <FacetedFilter
                    title={t("activity:import.review.filterSymbol")}
                    options={filterOptions.symbols}
                    selectedValues={symbolFilter}
                    onFilterChange={setSymbolFilter}
                  />
                )}
                {filterOptions.accounts.length > 0 && (
                  <FacetedFilter
                    title={t("activity:import.review.filterAccount")}
                    options={filterOptions.accounts}
                    selectedValues={accountFilter}
                    onFilterChange={setAccountFilter}
                  />
                )}
                <FacetedFilter
                  title={t("activity:import.review.filterStatus")}
                  options={filterOptions.statuses}
                  selectedValues={statusFilter}
                  onFilterChange={setStatusFilter}
                />
                {hasActiveFilters && (
                  <Button
                    variant="ghost"
                    size="sm"
                    className="text-muted-foreground h-7 text-xs"
                    onClick={clearFilters}
                  >
                    {t("activity:import.review.clearFilters")}
                  </Button>
                )}
              </div>
              <MappingTable
                mapping={displayMapping}
                headers={headers}
                data={previewRows}
                getRowNumber={rowNumberOf}
                isRowIncluded={isRowIncluded}
                onRowIncludedChange={setRowIncluded}
                includedRowsState={includedRowsState}
                onIncludeAllChange={setHeaderRowsIncluded}
                includeAllLabel={t(
                  hasActiveFilters
                    ? "activity:import.mapping.includeMatchingRows"
                    : "activity:import.mapping.includeAllRows",
                )}
                accounts={accounts}
                handleColumnMapping={handleColumnMapping}
                handleActivityTypeMapping={handleActivityTypeMapping}
                handleSymbolMapping={handleSymbolMapping}
                handleAccountIdMapping={handleAccountIdMapping}
                getMappedValue={getMappedValue}
                invalidSymbols={invalidSymbols}
                invalidAccounts={invalidAccounts}
                visibleFields={importProfile.visibleMappingFields}
                requiredFields={importProfile.requiredMappingFields}
                allowedActivityTypes={importProfile.allowedActivityTypes}
                getActivityTypeLabel={getActivityTypeLabel}
                className="min-h-0 flex-1"
              />
            </TabsContent>

            <TabsContent value="raw" className="m-0 flex min-h-0 flex-1 flex-col border-0 p-0">
              <CSVFileViewer data={csvData} className="min-h-0 w-full flex-1" />
            </TabsContent>
          </CardContent>
        </Tabs>
      </div>
    </div>
  );
}

export default MappingStepUnified;
