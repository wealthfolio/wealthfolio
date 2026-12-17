import type { HoldingCurrency } from "./holding-currency";
import { convert, holdingRate } from "./display-rates";
import { HoldingPerformanceHint } from "@/components/holding-performance-hint";
import { presentHoldingPerformance } from "@/lib/holding-performance";
import { HoldingPerformancePercent } from "@/components/holding-performance-percent";
import { TickerAvatar } from "@/components/ticker-avatar";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { HoldingType } from "@/lib/constants";
import { formatOptionSubtitle, parseOccSymbol } from "@/lib/occ-symbol";
import { Account, AccountScope, Holding } from "@/lib/types";
import { cn } from "@/lib/utils";
import {
  AmountDisplay,
  Badge,
  Input,
  Separator,
  useAmountFormatting,
  useDateFormatting,
  useNumberFormatting,
} from "@wealthfolio/ui";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Card, cardSurfaceClassName } from "@wealthfolio/ui/components/ui/card";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Skeleton } from "@wealthfolio/ui/components/ui/skeleton";
import { type ReactNode, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import { HoldingsMobileFilterSheet } from "./holdings-mobile-filter-sheet";
import { CashHoldingsSheet } from "./cash-holdings-sheet";
import {
  compareCashFirst,
  DEFAULT_HOLDINGS_VISIBILITY,
  hasNonDefaultHoldingsVisibility,
  isClosedPosition,
  type HoldingsVisibilityFilter,
} from "./holdings-visibility";
import { filterHoldingsByType } from "./holdings-type-filter";

type PerformanceMode = "daily" | "pnl" | "return";

interface HoldingsTableMobileProps {
  holdings: Holding[];
  isLoading: boolean;
  selectedTypes: string[];
  setSelectedTypes: (types: string[]) => void;
  accountFilter: AccountScope;
  onAccountScopeChange: (filter: AccountScope) => void;
  accounts: Account[];
  portfolios: { id: string; name: string }[];
  showAccountScope?: boolean;
  showSearch?: boolean;
  showFilterButton?: boolean;
  sortBy?: "symbol" | "marketValue";
  setSortBy?: (value: "symbol" | "marketValue") => void;
  performanceMode?: PerformanceMode;
  setPerformanceMode?: (value: PerformanceMode) => void;
  typeOptions?: { value: string; label: string }[];
  visibilityFilters?: HoldingsVisibilityFilter[];
  setVisibilityFilters?: (value: HoldingsVisibilityFilter[]) => void;
  showClosedPositions?: boolean;
  showRealizedPnl?: boolean;
  hasHiddenPositions?: boolean;
  holdingCurrency?: HoldingCurrency;
  toolbarActions?: ReactNode;
}

export const HoldingsTableMobile = ({
  holdings,
  isLoading,
  selectedTypes,
  setSelectedTypes,
  accountFilter,
  onAccountScopeChange,
  accounts,
  portfolios,
  showAccountScope = true,
  showSearch = true,
  showFilterButton = true,
  sortBy: controlledSortBy,
  setSortBy: controlledSetSortBy,
  performanceMode: controlledPerformanceMode,
  setPerformanceMode: controlledSetPerformanceMode,
  typeOptions,
  visibilityFilters = DEFAULT_HOLDINGS_VISIBILITY,
  setVisibilityFilters,
  showClosedPositions = true,
  showRealizedPnl = false,
  hasHiddenPositions = false,
  holdingCurrency,
  toolbarActions,
}: HoldingsTableMobileProps) => {
  const numberFormatting = useNumberFormatting();
  const dateFormatting = useDateFormatting();
  const amountFormatting = useAmountFormatting();

  const formatting = { ...dateFormatting, ...numberFormatting, ...amountFormatting };

  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  const [searchQuery, setSearchQuery] = useState("");
  const [isFilterSheetOpen, setIsFilterSheetOpen] = useState(false);
  const [cashCurrency, setCashCurrency] = useState<string | null>(null);
  const cashHolding = holdings.find(
    (holding) => holding.holdingType === HoldingType.CASH && holding.localCurrency === cashCurrency,
  );
  useEffect(() => {
    if (!cashHolding) setCashCurrency(null);
  }, [cashHolding]);

  // Internal state for uncontrolled mode
  const [internalSortBy, setInternalSortBy] = useState<"symbol" | "marketValue">("marketValue");
  const [internalPerformanceMode, setInternalPerformanceMode] = useState<PerformanceMode>("pnl");

  const sortBy = controlledSortBy ?? internalSortBy;
  const setSortBy = controlledSetSortBy ?? setInternalSortBy;
  const performanceMode = controlledPerformanceMode ?? internalPerformanceMode;
  const setPerformanceMode = controlledSetPerformanceMode ?? setInternalPerformanceMode;

  const hasActiveFilters = useMemo(() => {
    const hasAccountScope = showAccountScope && accountFilter.type !== "all";
    const hasTypeFilter = selectedTypes.length > 0;
    const hasVisibilityFilter = hasNonDefaultHoldingsVisibility(visibilityFilters);
    return hasAccountScope || hasTypeFilter || hasVisibilityFilter;
  }, [accountFilter, selectedTypes, showAccountScope, visibilityFilters]);

  const filteredHoldings = useMemo(() => {
    let result = [...holdings];

    result = filterHoldingsByType(result, selectedTypes);

    if (searchQuery) {
      const lowercasedQuery = searchQuery.toLowerCase();
      result = result.filter((holding) => {
        const nameMatch = holding.instrument?.name?.toLowerCase().includes(lowercasedQuery);
        const symbolMatch = holding.instrument?.symbol?.toLowerCase().includes(lowercasedQuery);

        return nameMatch || symbolMatch;
      });
    }

    return result.sort((a, b) => {
      const cashOrder = compareCashFirst(a, b);
      if (cashOrder !== 0) return cashOrder;

      if (sortBy === "marketValue") {
        const valA = a.marketValue?.base ?? 0;
        const valB = b.marketValue?.base ?? 0;
        return valB - valA; // Descending
      }

      const symbolA = a.instrument?.symbol?.toLowerCase() ?? "";
      const symbolB = b.instrument?.symbol?.toLowerCase() ?? "";
      if (symbolA && symbolB) {
        return symbolA.localeCompare(symbolB);
      }
      if (symbolA) {
        return -1;
      }
      if (symbolB) {
        return 1;
      }
      return 0;
    });
  }, [holdings, selectedTypes, searchQuery, sortBy]);

  return (
    <div className="space-y-3">
      {(showSearch || showFilterButton) && (
        <div className="flex items-center gap-2">
          {showSearch && (
            <Input
              placeholder={t("holdings:search_placeholder")}
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              className="bg-secondary/30 h-10 min-w-0 flex-1 rounded-full border-none"
            />
          )}
          {showFilterButton && (
            <Button
              variant="outline"
              size="icon"
              className="relative size-10 shrink-0 rounded-full"
              onClick={() => setIsFilterSheetOpen(true)}
              aria-label={t("holdings:open_holdings_filters")}
            >
              <Icons.ListFilter className="h-4 w-4" />
              {hasActiveFilters && (
                <span className="bg-destructive absolute end-0 top-0.5 h-2 w-2 rounded-full" />
              )}
            </Button>
          )}
          {holdingCurrency?.selector}
          {toolbarActions}
        </div>
      )}
      <div className="space-y-2">
        {isLoading ? (
          <>
            <Skeleton className="h-20 w-full rounded-lg" />
            <Skeleton className="h-20 w-full rounded-lg" />
            <Skeleton className="h-20 w-full rounded-lg" />
            <Skeleton className="h-20 w-full rounded-lg" />
          </>
        ) : filteredHoldings.length > 0 ? (
          filteredHoldings.map((holding) => {
            const symbol = holding.instrument?.symbol ?? holding.id;
            const isCash = holding.holdingType === HoldingType.CASH || symbol.startsWith("$CASH");
            const isClosed = isClosedPosition(holding);
            const display = holdingRate(holding, holdingCurrency?.display);
            const basis = display ? "base" : "local";
            const performance = presentHoldingPerformance(holding, performanceMode, basis);
            const parsedOption = isCash ? null : parseOccSymbol(symbol);
            const avatarSymbol = isCash
              ? `CASH:${holding.localCurrency}`
              : parsedOption
                ? parsedOption.underlying
                : symbol;
            const displaySymbol = isCash
              ? symbol.split("-")[0]
              : parsedOption
                ? parsedOption.underlying
                : symbol;
            const subtitle = isCash
              ? t("holdings:cash_balance")
              : parsedOption
                ? formatOptionSubtitle(
                    parsedOption,
                    holding.instrument?.currency ?? holding.localCurrency,
                    formatting,
                  )
                : (holding.instrument?.name ?? null);
            const assetId = holding.instrument?.id;
            const isNavigable = !isCash && assetId && !assetId.startsWith("$CASH");
            const content = (
              <div className="flex items-center justify-between">
                <div className="flex flex-1 items-center gap-3 overflow-hidden">
                  <TickerAvatar
                    symbol={avatarSymbol}
                    exchangeMic={holding.instrument?.exchangeMic}
                    instrumentType={holding.instrument?.instrumentType}
                    assetId={holding.instrument?.id}
                    className="h-10 w-10"
                  />
                  <div className="flex-1 overflow-hidden">
                    <div className="flex items-center gap-1.5">
                      <p className="truncate font-semibold">{displaySymbol}</p>
                      {isClosed && (
                        <Badge variant="outline" className="text-2xs h-4 px-1 py-0">
                          {t("holdings:closed")}
                        </Badge>
                      )}
                    </div>
                    {subtitle && (
                      <p className="text-muted-foreground truncate text-sm">{subtitle}</p>
                    )}
                  </div>
                </div>
                <div className="ms-2 text-end">
                  {isClosed ? (
                    <p className="text-muted-foreground font-medium">—</p>
                  ) : (
                    <AmountDisplay
                      value={convert(holding.marketValue?.[basis], display)}
                      currency={display?.currency ?? holding.localCurrency}
                      isHidden={isBalanceHidden}
                      className="font-medium"
                    />
                  )}
                  {isCash && (
                    <p className="text-muted-foreground text-xs">
                      {t("holdings:weight_value", {
                        value:
                          holding.weight == null ? "—" : formatting.formatPercent(holding.weight),
                      })}
                    </p>
                  )}
                  {!isCash &&
                    (isClosed && performanceMode === "daily" ? (
                      <p className="text-muted-foreground text-xs">—</p>
                    ) : (
                      <HoldingPerformanceHint
                        isFallback={performance.isFallback}
                        insideLink={Boolean(isNavigable)}
                      >
                        <div className="flex items-center justify-end gap-1">
                          <AmountDisplay
                            value={convert(performance.amount, display)}
                            currency={display?.currency ?? holding.localCurrency}
                            isHidden={isBalanceHidden}
                            colorFormat
                            className="text-xs"
                          />
                          <Separator orientation="vertical" className="mx-1 h-4" />
                          <HoldingPerformancePercent
                            value={performance.percent}
                            className="text-xs"
                          />
                        </div>
                      </HoldingPerformanceHint>
                    ))}
                  {showRealizedPnl && !isCash && !isClosed && performanceMode === "pnl" && (
                    <p className="text-muted-foreground text-xs">
                      {t("holdings:realized_pnl")}{" "}
                      <AmountDisplay
                        value={convert(holding.realizedGain?.[basis], display)}
                        currency={display?.currency ?? holding.localCurrency}
                        isHidden={isBalanceHidden}
                        colorFormat
                      />
                    </p>
                  )}
                </div>
              </div>
            );
            return isCash ? (
              <button
                key={holding.id}
                type="button"
                onClick={() => setCashCurrency(holding.localCurrency)}
                aria-label={t("holdings:details_for", {
                  name: t("holdings:cash_with_currency", { currency: holding.localCurrency }),
                })}
                className={cn(
                  cardSurfaceClassName,
                  "hover:bg-muted/50 focus-visible:ring-ring block w-full p-3 text-start outline-none transition-colors focus-visible:ring-2",
                )}
              >
                {content}
              </button>
            ) : isNavigable ? (
              <Link
                key={holding.id}
                to={`/holdings/${encodeURIComponent(assetId)}`}
                state={{ holding }}
                aria-description={
                  performance.isFallback ? t("holdings:unrealized_only_hint") : undefined
                }
                className={cn(
                  cardSurfaceClassName,
                  "hover:bg-muted/50 block p-3 transition-colors",
                )}
              >
                {content}
              </Link>
            ) : (
              <Card key={holding.id} className="p-3">
                {content}
              </Card>
            );
          })
        ) : (
          <div className="flex h-48 flex-col items-center justify-center rounded-lg border border-dashed p-8 text-center">
            <h3 className="text-lg font-medium">{t("holdings:no_positions_found")}</h3>
            <p className="text-muted-foreground text-sm">
              {holdings.length === 0 && !hasHiddenPositions
                ? t("holdings:add_activities_prompt")
                : t("holdings:try_adjusting_filters")}
            </p>
          </div>
        )}
      </div>

      {cashHolding && (
        <CashHoldingsSheet
          currency={cashHolding.localCurrency}
          accountFilter={accountFilter}
          accounts={accounts}
          onClose={() => setCashCurrency(null)}
        />
      )}

      {/* Filter Sheet */}
      <HoldingsMobileFilterSheet
        open={isFilterSheetOpen}
        onOpenChange={setIsFilterSheetOpen}
        accountFilter={accountFilter}
        onAccountScopeChange={onAccountScopeChange}
        accounts={accounts}
        portfolios={portfolios}
        selectedTypes={selectedTypes}
        setSelectedTypes={setSelectedTypes}
        showAccountScope={showAccountScope}
        sortBy={sortBy}
        setSortBy={setSortBy}
        performanceMode={performanceMode}
        setPerformanceMode={setPerformanceMode}
        typeOptions={typeOptions}
        visibilityFilters={visibilityFilters}
        setVisibilityFilters={setVisibilityFilters}
        showClosedPositions={showClosedPositions}
      />
    </div>
  );
};

export default HoldingsTableMobile;
