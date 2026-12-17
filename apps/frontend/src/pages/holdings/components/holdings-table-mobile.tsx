import type { HoldingCurrency } from "./holding-currency";
import { type DisplayRate, convert, holdingRate } from "./display-rates";
import { HoldingPerformanceHint } from "@/components/holding-performance-hint";
import { presentHoldingPerformance, type HoldingPerformanceMode } from "@/lib/holding-performance";
import { TickerAvatar } from "@/components/ticker-avatar";
import { ListDisplayMenu, ViewMenuOptions, type ListDisplayOption } from "@/components/view-menu";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { usePersistentState } from "@/hooks/use-persistent-state";
import { HoldingType } from "@/lib/constants";
import { sumAmounts } from "@/lib/monetary-value";
import { formatOptionSubtitle, parseOccSymbol } from "@/lib/occ-symbol";
import { Account, AccountScope, Holding } from "@/lib/types";
import {
  AmountDisplay,
  Badge,
  Input,
  useAmountFormatting,
  useDateFormatting,
  useNumberFormatting,
} from "@wealthfolio/ui";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Card } from "@wealthfolio/ui/components/ui/card";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Skeleton } from "@wealthfolio/ui/components/ui/skeleton";
import { type ReactNode, useEffect, useId, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import {
  HOLDING_PHONE_ROW_CLASS,
  HoldingPhonePerformance,
  HoldingPhoneRowContent,
  SignedAmount,
} from "./holding-phone-row";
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

/** What a row shows beside the holding's value and performance. */
const DEFAULT_LIST_DISPLAY = { realizedPnl: false, weight: false };

const isCashRow = (holding: Holding) =>
  holding.holdingType === HoldingType.CASH || !!holding.instrument?.symbol?.startsWith("$CASH");

/**
 * What a group of rows is worth, once that says more than its one row. As on the
 * desktop, a holding without a weight means the figures are incomplete.
 */
function groupTotal(
  holdings: Holding[],
  selected?: DisplayRate,
): { value: number; currency: string } | null {
  if (holdings.length < 2 || holdings.some((holding) => holding.weight == null)) return null;
  if (holdings.every(isClosedPosition)) return null;
  if (!selected) {
    const value = sumAmounts(holdings.map((holding) => holding.marketValue?.base));
    return value === null ? null : { value, currency: holdings[0].baseCurrency };
  }
  const value = sumAmounts(
    holdings.map((holding) => {
      const display = holdingRate(holding, selected);
      return convert(holding.marketValue?.[display ? "base" : "local"], display);
    }),
  );
  return value === null ? null : { value, currency: selected.currency };
}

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
  performanceMode?: HoldingPerformanceMode;
  setPerformanceMode?: (value: HoldingPerformanceMode) => void;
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
  const listId = useId();
  const [searchQuery, setSearchQuery] = useState("");
  const [isFilterSheetOpen, setIsFilterSheetOpen] = useState(false);
  const [display, setDisplay] = usePersistentState("holdings-list-display", DEFAULT_LIST_DISPLAY);
  const [cashCurrency, setCashCurrency] = useState<string | null>(null);
  const cashHolding = holdings.find(
    (holding) => holding.holdingType === HoldingType.CASH && holding.localCurrency === cashCurrency,
  );
  useEffect(() => {
    if (!cashHolding) setCashCurrency(null);
  }, [cashHolding]);

  // Internal state for uncontrolled mode
  const [internalSortBy, setInternalSortBy] = useState<"symbol" | "marketValue">("marketValue");
  const [internalPerformanceMode, setInternalPerformanceMode] =
    useState<HoldingPerformanceMode>("pnl");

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

  const selected = holdingCurrency?.display;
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

  const performanceLabels: Record<HoldingPerformanceMode, string> = {
    daily: t("holdings:daily"),
    unrealized: t("holdings:unrealized_pnl"),
    pnl: t("holdings:pnl"),
    return: t("holdings:return"),
  };
  const hasRealizedPnl = showRealizedPnl && performanceMode === "pnl";
  const displayOptions: ListDisplayOption[] = [
    ...(hasRealizedPnl
      ? [
          {
            id: "realizedPnl",
            label: t("holdings:realized_pnl"),
            checked: display.realizedPnl,
            onChange: (realizedPnl: boolean) => setDisplay({ ...display, realizedPnl }),
          },
        ]
      : []),
    {
      id: "weight",
      label: t("holdings:weight"),
      checked: display.weight,
      onChange: (weight) => setDisplay({ ...display, weight }),
    },
  ];
  const groups = [
    { id: "cash", label: t("holdings:group_cash"), rows: filteredHoldings.filter(isCashRow) },
    {
      id: "investments",
      label: t("holdings:group_investments"),
      rows: filteredHoldings.filter((holding) => !isCashRow(holding)),
      // What the figures under each value measure.
      metric: performanceLabels[performanceMode],
    },
  ].filter((group) => group.rows.length > 0);

  const renderRow = (holding: Holding) => {
    const symbol = holding.instrument?.symbol ?? holding.id;
    const weight = holding.weight == null ? null : formatting.formatPercent(holding.weight);
    const displayRate = holdingRate(holding, selected);
    const basis = displayRate ? "base" : "local";
    const currency = displayRate?.currency ?? holding.localCurrency;

    if (isCashRow(holding)) {
      return (
        <button
          key={holding.id}
          type="button"
          onClick={() => setCashCurrency(holding.localCurrency)}
          aria-label={t("holdings:details_for", {
            name: t("holdings:cash_with_currency", { currency: holding.localCurrency }),
          })}
          className={HOLDING_PHONE_ROW_CLASS}
        >
          <HoldingPhoneRowContent
            avatar={
              <TickerAvatar
                symbol={`CASH:${holding.localCurrency}`}
                assetId={holding.instrument?.id}
                className="size-8 shrink-0"
              />
            }
            title={symbol.split("-")[0]}
            subtitle={t("holdings:cash_balance")}
            performance={
              <span className="text-muted-foreground shrink-0 tabular-nums">
                {t("holdings:weight_value", { value: weight ?? "—" })}
              </span>
            }
            value={
              <AmountDisplay
                value={convert(holding.marketValue?.[basis], displayRate)}
                currency={currency}
                isHidden={isBalanceHidden}
              />
            }
          />
        </button>
      );
    }

    const isClosed = isClosedPosition(holding);
    const performance = presentHoldingPerformance(holding, performanceMode, basis);
    const parsedOption = parseOccSymbol(symbol);
    const title = parsedOption ? parsedOption.underlying : symbol;
    const name = parsedOption
      ? formatOptionSubtitle(
          parsedOption,
          holding.instrument?.currency ?? holding.localCurrency,
          formatting,
        )
      : holding.instrument?.name;
    const assetId = holding.instrument?.id;
    const isNavigable = !!assetId && !assetId.startsWith("$CASH");
    const content = (
      <HoldingPhoneRowContent
        avatar={
          <TickerAvatar
            symbol={title}
            exchangeMic={holding.instrument?.exchangeMic}
            instrumentType={holding.instrument?.instrumentType}
            assetId={assetId}
            // Without a logo, four letters do not fit this size.
            fallbackLabel={title.slice(0, 3)}
            className="size-8 shrink-0"
          />
        }
        title={title}
        badge={
          isClosed && (
            <Badge variant="outline" className="text-2xs h-4 px-1 py-0">
              {t("holdings:closed")}
            </Badge>
          )
        }
        subtitle={[display.weight && !isClosed && weight, name].filter(Boolean).join(" · ")}
        value={
          isClosed ? (
            <span className="text-muted-foreground">—</span>
          ) : (
            <AmountDisplay
              value={convert(holding.marketValue?.[basis], displayRate)}
              currency={currency}
              isHidden={isBalanceHidden}
            />
          )
        }
        performance={
          isClosed && (performanceMode === "daily" || performanceMode === "unrealized") ? (
            <span className="text-muted-foreground">—</span>
          ) : (
            <HoldingPerformanceHint isFallback={performance.isFallback} insideLink={isNavigable}>
              <HoldingPhonePerformance
                amount={convert(performance.amount, displayRate)}
                percent={performance.percent}
                currency={currency}
                isHidden={isBalanceHidden}
              />
            </HoldingPerformanceHint>
          )
        }
        footer={
          hasRealizedPnl &&
          display.realizedPnl &&
          !isClosed && (
            <>
              <span className="text-muted-foreground">{t("holdings:realized_pnl")}</span>{" "}
              <SignedAmount
                value={convert(holding.realizedGain?.[basis], displayRate)}
                currency={currency}
                isHidden={isBalanceHidden}
              />
            </>
          )
        }
      />
    );
    return isNavigable ? (
      <Link
        key={holding.id}
        to={`/holdings/${encodeURIComponent(assetId)}`}
        state={{ holding }}
        aria-description={performance.isFallback ? t("holdings:unrealized_only_hint") : undefined}
        className={HOLDING_PHONE_ROW_CLASS}
      >
        {content}
      </Link>
    ) : (
      <div key={holding.id} className={HOLDING_PHONE_ROW_CLASS}>
        {content}
      </div>
    );
  };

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
            <ListDisplayMenu options={displayOptions}>
              <ViewMenuOptions
                title={t("holdings:sort_by")}
                value={sortBy}
                onChange={setSortBy}
                options={[
                  { value: "marketValue", label: t("holdings:market_value_toggle") },
                  { value: "symbol", label: t("holdings:symbol") },
                ]}
              />
              <ViewMenuOptions
                title={t("common:performance")}
                value={performanceMode}
                onChange={setPerformanceMode}
                options={(["daily", "unrealized", "pnl", "return"] as const).map((value) => ({
                  value,
                  label: performanceLabels[value],
                }))}
              />
            </ListDisplayMenu>
          )}
          {showFilterButton && (
            <Button
              variant="outline"
              size="icon"
              className="size-9 shrink-0"
              onClick={() => setIsFilterSheetOpen(true)}
              aria-label={t("holdings:open_holdings_filters")}
            >
              <div className="relative">
                <Icons.ListFilter className="h-4 w-4" />
                {hasActiveFilters && (
                  <span className="bg-primary absolute -start-[1.5px] -top-1 h-2 w-2 rounded-full" />
                )}
              </div>
            </Button>
          )}
          {holdingCurrency?.selector}
          {toolbarActions}
        </div>
      )}
      {isLoading ? (
        <div className="space-y-2">
          <Skeleton className="h-14 w-full rounded-lg" />
          <Skeleton className="h-14 w-full rounded-lg" />
          <Skeleton className="h-14 w-full rounded-lg" />
          <Skeleton className="h-14 w-full rounded-lg" />
        </div>
      ) : groups.length > 0 ? (
        groups.map((group) => {
          const total = groupTotal(group.rows, selected);
          return (
            <section key={group.id} aria-labelledby={`${listId}-${group.id}`}>
              <div className="flex items-baseline justify-between gap-2 px-3 pb-1.5 text-xs">
                <h3 id={`${listId}-${group.id}`} className="font-medium">
                  {group.label}
                  {total !== null && (
                    <span className="text-muted-foreground font-normal tabular-nums">
                      {" · "}
                      <AmountDisplay
                        value={total.value}
                        currency={total.currency}
                        isHidden={isBalanceHidden}
                      />
                    </span>
                  )}
                </h3>
                {group.metric && <span className="text-muted-foreground">{group.metric}</span>}
              </div>
              <Card className="overflow-hidden">{group.rows.map(renderRow)}</Card>
            </section>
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
        typeOptions={typeOptions}
        visibilityFilters={visibilityFilters}
        setVisibilityFilters={setVisibilityFilters}
        showClosedPositions={showClosedPositions}
      />
    </div>
  );
};

export default HoldingsTableMobile;
