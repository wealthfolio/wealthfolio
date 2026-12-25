import { Button, Icons, Input } from "@wealthfolio/ui";
import { PhoneSelectButton } from "@/components/phone-selection";
import { ListDisplayMenu, ViewMenuOptions, type ListDisplayOption } from "@/components/view-menu";
import { ActivityType } from "@/lib/constants";
import { Account, AccountScope, PortfolioWithAccounts } from "@/lib/types";
import type { ActivityStatusFilter } from "../hooks/use-activity-search";
import type { SymbolFilterOption } from "../utils/symbol-filter";
import { useState, type ComponentProps } from "react";
import { useTranslation } from "react-i18next";
import type { DateRange } from "react-day-picker";
import { ActivityMobileFilterSheet } from "./activity-mobile-filter-sheet";

interface ActivityMobileControlsProps {
  accounts: Account[];
  portfolios: PortfolioWithAccounts[];
  searchQuery: string;
  onSearchQueryChange: (value: string) => void;
  accountScope: AccountScope;
  selectedActivityTypes: ActivityType[];
  /**
   * Status and instrument type have no control in the mobile sheet, but they
   * are set from the desktop toolbar and from the needs-review banner and they
   * persist — so they still have to count towards the active-filter dot, and
   * the reset below has to be able to clear them.
   */
  statusFilter: ActivityStatusFilter;
  selectedInstrumentTypes: string[];
  symbolOptions: SymbolFilterOption[];
  selectedAssetIds: string[];
  dateRange: DateRange | undefined;
  onResetFilters: () => void;
  isCompactView: boolean;
  onCompactViewChange: (isCompact: boolean) => void;
  /** Switches for what compact rows show. */
  displayOptions: ListDisplayOption[];
  /** Turns selecting rows on and off. */
  selection: ComponentProps<typeof PhoneSelectButton>;
  onFilterChange: (next: {
    activityTypes: ActivityType[];
    dateRange: DateRange | undefined;
    accountScope: AccountScope;
    statusFilter: ActivityStatusFilter;
    instrumentTypes: string[];
    assetIds: string[];
  }) => void;
}

export function ActivityMobileControls({
  accounts,
  portfolios,
  searchQuery,
  onSearchQueryChange,
  accountScope,
  selectedActivityTypes,
  statusFilter,
  selectedInstrumentTypes,
  symbolOptions,
  selectedAssetIds,
  dateRange,
  onResetFilters,
  isCompactView,
  onCompactViewChange,
  displayOptions,
  selection,
  onFilterChange,
}: ActivityMobileControlsProps) {
  const { t } = useTranslation();
  const [isFilterSheetOpen, setIsFilterSheetOpen] = useState(false);

  const hasActiveFilters =
    searchQuery.trim().length > 0 ||
    accountScope.type !== "all" ||
    selectedActivityTypes.length > 0 ||
    statusFilter !== "all" ||
    selectedInstrumentTypes.length > 0 ||
    selectedAssetIds.length > 0 ||
    !!dateRange?.from ||
    !!dateRange?.to;

  return (
    <>
      <div className="flex shrink-0 items-center gap-2 pt-2">
        <Input
          placeholder={t("activity:search_placeholder")}
          value={searchQuery}
          onChange={(e) => onSearchQueryChange(e.target.value)}
          className="bg-secondary/30 h-10 flex-1 rounded-full border-none md:h-12"
        />
        <PhoneSelectButton {...selection} />
        {/* Detailed cards show every field, so they have nothing to switch. */}
        <ListDisplayMenu options={isCompactView ? displayOptions : []}>
          <ViewMenuOptions
            title={t("activity:view_mode")}
            value={isCompactView ? "compact" : "detailed"}
            onChange={(view) => onCompactViewChange(view === "compact")}
            options={[
              { value: "compact", label: t("activity:compact_view") },
              { value: "detailed", label: t("activity:detailed_view") },
            ]}
          />
        </ListDisplayMenu>
        <Button
          variant="outline"
          size="icon"
          className="size-9 flex-shrink-0"
          onClick={() => setIsFilterSheetOpen(true)}
          aria-label={t("common:filter")}
        >
          <div className="relative">
            <Icons.ListFilter className="h-4 w-4" />
            {hasActiveFilters && (
              <span className="bg-primary absolute -start-[1.5px] -top-1 h-2 w-2 rounded-full" />
            )}
          </div>
        </Button>
      </div>

      <ActivityMobileFilterSheet
        open={isFilterSheetOpen}
        onOpenChange={setIsFilterSheetOpen}
        accountScope={accountScope}
        accounts={accounts}
        portfolios={portfolios}
        selectedActivityTypes={selectedActivityTypes}
        dateRange={dateRange}
        statusFilter={statusFilter}
        selectedInstrumentTypes={selectedInstrumentTypes}
        symbolOptions={symbolOptions}
        selectedAssetIds={selectedAssetIds}
        setFilters={onFilterChange}
        hasActiveFilters={hasActiveFilters}
        onResetFilters={onResetFilters}
      />
    </>
  );
}
