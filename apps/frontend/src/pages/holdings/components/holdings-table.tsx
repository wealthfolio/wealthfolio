import { profilePreferenceKey } from "@/hooks/use-persistent-state";
import { usesLegacyPreferences } from "@/features/profiles/session";
import { formatOptionSubtitle, parseOccSymbol } from "@/lib/occ-symbol";
import type { ColumnDef, HeaderContext } from "@tanstack/react-table";
import {
  Badge,
  GainPercent,
  useAmountFormatting,
  useNumberFormatting,
  type FormattingApi,
  useDateFormatting,
} from "@wealthfolio/ui";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { DataTable } from "@wealthfolio/ui/components/ui/data-table";
import { DataTableColumnHeader } from "@wealthfolio/ui/components/ui/data-table/data-table-column-header";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@wealthfolio/ui/components/ui/dropdown-menu";
import { Icons } from "@wealthfolio/ui/components/ui/icons";

import { TickerAvatar } from "@/components/ticker-avatar";
import { HoldingPerformancePercent } from "@/components/holding-performance-percent";
import {
  HOLDINGS_TABLE_DENSITY,
  PERCENT_BADGE,
  ROW_ACTIONS_TRIGGER,
} from "./holdings-table-styles";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { HoldingType } from "@/lib/constants";
import { getBaseHoldingPerformancePercent } from "@/lib/holding-performance";
import { subtractAmounts, sumAmounts } from "@/lib/monetary-value";
import { useSettingsContext } from "@/lib/settings-provider";
import { Account, AccountScope, Holding, MonetaryValue } from "@/lib/types";
import { AmountDisplay, PriceDisplay, QuantityDisplay } from "@wealthfolio/ui";
import { Skeleton } from "@wealthfolio/ui/components/ui/skeleton";
import { Tooltip, TooltipContent, TooltipTrigger } from "@wealthfolio/ui/components/ui/tooltip";
import type { TFunction } from "i18next";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate, type NavigateFunction } from "react-router-dom";
import { HoldingsStatusSegmentedControl } from "./holdings-status-control";
import { isCashHolding, isClosedPosition } from "./holdings-visibility";
import type { HoldingsVisibilityFilter } from "./holdings-visibility";
import { CashHoldingsSheet } from "./cash-holdings-sheet";
import {
  getHoldingTypeFilterOption,
  getHoldingTypeFilterValue,
  getHoldingTypeTranslationKey,
} from "./holdings-type-filter";

// Helper function to get display value and currency based on toggle state
const getDisplayValueAndCurrency = (
  holding: Holding,
  valueInBase: number | null | undefined,
  showConvertedToBase: boolean,
): { value: number | null; currency: string } => {
  return {
    value: showConvertedToBase ? (valueInBase ?? null) : holding.marketValue.local,
    currency: showConvertedToBase ? holding.baseCurrency : holding.localCurrency,
  };
};

const getAveragePrice = (holding: Holding): number | null => {
  const costBasis = holding.costBasis?.local;
  if (isCashHolding(holding) || costBasis == null || holding.quantity === 0) {
    return null;
  }

  const symbol = holding.instrument?.symbol ?? holding.id;
  const isOption = !!parseOccSymbol(symbol);
  const contractMultiplier = holding.contractMultiplier ?? 1;
  const costUnits =
    isOption && contractMultiplier > 0 ? holding.quantity * contractMultiplier : holding.quantity;

  return costUnits !== 0 ? costBasis / costUnits : null;
};

const getDisposedCostBasis = (holding: Holding): MonetaryValue | null => {
  if (holding.returnBasis == null || holding.realizedGain == null) {
    return null;
  }

  return {
    local: subtractAmounts(holding.returnBasis.local, holding.costBasis?.local),
    base: subtractAmounts(holding.returnBasis.base, holding.costBasis?.base),
  };
};

const getClosingCashFlow = (holding: Holding): MonetaryValue | null => {
  const costBasis = getDisposedCostBasis(holding);
  if (costBasis == null || holding.realizedGain == null) {
    return null;
  }

  return {
    local: sumAmounts([costBasis.local, holding.realizedGain.local]),
    base: sumAmounts([costBasis.base, holding.realizedGain.base]),
  };
};

const CLOSED_POSITION_COLUMN_IDS = new Set([
  "symbol",
  "closedCostBasis",
  "saleProceeds",
  "closedRealizedPnl",
  "realizedReturn",
  "symbolName",
  "holdingType",
  "currency",
  "actions",
]);

const CLOSED_ONLY_COLUMN_IDS = new Set([
  "closedCostBasis",
  "saleProceeds",
  "closedRealizedPnl",
  "realizedReturn",
]);

export const HoldingsTable = ({
  holdings,
  isLoading,
  onClassify,
  visibilityFilters,
  setVisibilityFilters,
  showClosedPositions = true,
  accountFilter = { type: "all" },
  accounts = [],
}: {
  holdings: Holding[];
  isLoading: boolean;
  onClassify?: (holding: Holding) => void;
  visibilityFilters?: HoldingsVisibilityFilter[];
  setVisibilityFilters?: (value: HoldingsVisibilityFilter[]) => void;
  showClosedPositions?: boolean;
  accountFilter?: AccountScope;
  accounts?: Account[];
}) => {
  const { t, i18n } = useTranslation();
  const formatting = useNumberFormatting();
  const amountFormatting = useAmountFormatting();
  const dateFormatting = useDateFormatting();
  const navigate = useNavigate();
  const { isBalanceHidden } = useBalancePrivacy();
  const { settings } = useSettingsContext();
  const [showConvertedValues, setShowConvertedValues] = useState(false);
  const [cashCurrency, setCashCurrency] = useState<string | null>(null);
  // Column changes remount cells, so restore focus to the current cash button.
  const cashTriggers = useRef(new Map<string, HTMLButtonElement>());
  const registerCashTrigger = useCallback((currency: string, element: HTMLButtonElement | null) => {
    if (element) cashTriggers.current.set(currency, element);
    else cashTriggers.current.delete(currency);
  }, []);
  const cashHolding = holdings.find(
    (holding) => isCashHolding(holding) && holding.localCurrency === cashCurrency,
  );
  useEffect(() => {
    if (!cashHolding) setCashCurrency(null);
  }, [cashHolding]);
  const handleCashClick = useCallback(
    (holding: Holding) => setCashCurrency(holding.localCurrency),
    [],
  );
  const isClosedView = visibilityFilters?.length === 1 && visibilityFilters[0] === "closed";

  const baseCurrency = settings?.baseCurrency ?? holdings[0]?.baseCurrency;
  const hasMultipleCurrencies = holdings.some((holding) => {
    if (!baseCurrency || !holding.localCurrency) {
      return false;
    }

    return holding.localCurrency.toUpperCase() !== baseCurrency.toUpperCase();
  });

  // DataTable renders each `cell` as a component, so a new column array remounts every cell.
  const columns = useMemo(
    () =>
      getColumns(
        t,
        isBalanceHidden,
        showConvertedValues,
        formatting,
        amountFormatting,
        dateFormatting,
        navigate,
        handleCashClick,
        registerCashTrigger,
        baseCurrency,
        onClassify,
      ).filter((column) => {
        if (!("id" in column) || column.id == null) return false;
        return isClosedView
          ? CLOSED_POSITION_COLUMN_IDS.has(column.id)
          : !CLOSED_ONLY_COLUMN_IDS.has(column.id);
      }),
    [
      t,
      isBalanceHidden,
      showConvertedValues,
      formatting,
      amountFormatting,
      dateFormatting,
      navigate,
      handleCashClick,
      registerCashTrigger,
      baseCurrency,
      onClassify,
      isClosedView,
    ],
  );

  if (isLoading) {
    return (
      <div className="space-y-4 pt-6">
        <Skeleton className="h-12 w-full" />
        <Skeleton className="h-12 w-full" />
        <Skeleton className="h-12 w-full" />
        <Skeleton className="h-12 w-full" />
      </div>
    );
  }

  const uniqueTypesSet = new Set();
  const assetsTypes: { label: string; value: string }[] = holdings.reduce(
    (result: { label: string; value: string }[], holding) => {
      const option = getHoldingTypeFilterOption(holding, t("holdings:cash"));
      if (option && !uniqueTypesSet.has(option.value)) {
        uniqueTypesSet.add(option.value);
        result.push({
          label: t(getHoldingTypeTranslationKey(option.value), {
            defaultValue: option.fallbackLabel,
          }).toLocaleUpperCase(i18n.resolvedLanguage),
          value: option.value,
        });
      }
      return result;
    },
    [],
  );

  const filters = [
    {
      id: "holdingType",
      title: t("holdings:type"),
      options: assetsTypes,
    },
  ];

  return (
    <div className={`flex h-full flex-col ${HOLDINGS_TABLE_DENSITY}`}>
      <DataTable
        data={holdings}
        columns={columns}
        searchBy="symbol"
        filters={filters}
        showColumnToggle={true}
        enableColumnReordering={true}
        storageKey={profilePreferenceKey("holdings-table-v4")}
        fallbackStorageKey={usesLegacyPreferences() ? "holdings-table-v4" : undefined}
        defaultColumnVisibility={
          isClosedView
            ? {
                currency: false,
                holdingType: false,
                symbolName: false,
              }
            : {
                currency: false,
                symbolName: false,
                holdingType: false,
                avgPrice: false,
                weight: false,
                bookValue: false,
                totalPnl: false,
                unrealizedPnl: false,
                realizedPnl: false,
                income: false,
                dayPnl: false,
              }
        }
        defaultSorting={[{ id: "symbol", desc: false }]}
        scrollable={true}
        toolbarView={
          visibilityFilters && setVisibilityFilters ? (
            <HoldingsStatusSegmentedControl
              value={visibilityFilters}
              onChange={setVisibilityFilters}
              showClosedPositions={showClosedPositions}
            />
          ) : undefined
        }
        toolbarActions={
          <div className="me-2 flex items-center gap-2">
            {hasMultipleCurrencies && (
              <Tooltip>
                <TooltipTrigger
                  render={
                    <Button
                      variant="outline"
                      size="icon"
                      onClick={() => setShowConvertedValues(!showConvertedValues)}
                      className="h-8 w-8 rounded-lg"
                      aria-label={t("holdings:show_values_in", {
                        currency: showConvertedValues
                          ? t("holdings:asset_currency")
                          : t("holdings:base_currency"),
                      })}
                    />
                  }
                >
                  {showConvertedValues ? (
                    <Icons.Globe className="h-4 w-4" />
                  ) : (
                    <Icons.DollarSign className="h-4 w-4" />
                  )}
                </TooltipTrigger>
                <TooltipContent>
                  <p>
                    {t("holdings:show_values_in", {
                      currency: showConvertedValues
                        ? t("holdings:asset_currency")
                        : t("holdings:base_currency"),
                    })}
                  </p>
                </TooltipContent>
              </Tooltip>
            )}
          </div>
        }
      />
      {cashHolding && (
        <CashHoldingsSheet
          currency={cashHolding.localCurrency}
          accountFilter={accountFilter}
          accounts={accounts}
          onClose={() => setCashCurrency(null)}
          finalFocus={() => cashTriggers.current.get(cashHolding.localCurrency) ?? null}
        />
      )}
    </div>
  );
};

export default HoldingsTable;

// A value the host could not compute is null, while an absent figure (no realized gain
// yet) is undefined and adds nothing. One null makes the whole total unknown: leaving
// that holding out would show a smaller sum as if it were complete.
const sumOrNull = (values: (number | null | undefined)[]): number | null => {
  let sum = 0;
  for (const value of values) {
    if (value === null) return null;
    sum += value ?? 0;
  }
  return sum;
};

// Totals sum each holding's base-currency value whatever the display toggle shows:
// local values in different currencies cannot be added together.
const totalsFooter = (
  selector: (holding: Holding) => number | null | undefined,
  config: { baseCurrency: string | undefined; isHidden: boolean; colorFormat?: boolean },
) =>
  function TotalsFooterCell({ table }: HeaderContext<Holding, unknown>) {
    const total = sumOrNull(table.getFilteredRowModel().rows.map((row) => selector(row.original)));
    return (
      <div className="flex min-h-10 flex-col items-end justify-center px-4">
        <AmountDisplay
          value={total}
          currency={config.baseCurrency ?? ""}
          colorFormat={config.colorFormat}
          isHidden={config.isHidden}
        />
        {config.baseCurrency ? (
          <div className="text-muted-foreground text-xs">{config.baseCurrency}</div>
        ) : null}
      </div>
    );
  };

const getColumns = (
  t: TFunction,
  isHidden: boolean,
  showConvertedValues: boolean,
  formatting: Pick<FormattingApi, "formatPercent">,
  amountFormatting: Pick<FormattingApi, "formatPrice">,
  dateFormatting: Pick<FormattingApi, "formatCalendarDate">,
  navigate: NavigateFunction,
  onCashClick: (holding: Holding) => void,
  registerCashTrigger: (currency: string, element: HTMLButtonElement | null) => void,
  baseCurrency: string | undefined,
  onClassify?: (holding: Holding) => void,
): ColumnDef<Holding>[] => [
  {
    id: "symbol",
    accessorKey: "instrument.symbol",
    header: ({ column }) => (
      <DataTableColumnHeader column={column} title={t("holdings:position")} />
    ),
    meta: {
      label: t("holdings:position"),
    },
    cell: ({ row }) => {
      const holding = row.original;
      const symbol = holding.instrument?.symbol ?? holding.id;
      const isCash = holding.holdingType === HoldingType.CASH;
      const isClosed = isClosedPosition(holding);

      // Parse OCC symbol for options
      const parsedOption = isCash ? null : parseOccSymbol(symbol);
      const displaySymbol = parsedOption ? parsedOption.underlying : symbol;
      const avatarSymbol = isCash
        ? `CASH:${holding.localCurrency}`
        : parsedOption
          ? parsedOption.underlying
          : symbol;

      // Option subtitle: "Mar 29 $150.00 CALL"
      const optionSubtitle = parsedOption
        ? formatOptionSubtitle(
            parsedOption,
            holding.instrument?.currency ?? holding.localCurrency,
            { ...amountFormatting, ...dateFormatting },
          )
        : null;

      const handleNavigate = () => {
        // Use instrument.id (asset ID) for navigation, not symbol (which may be stripped)
        const navSymbol = holding.instrument?.id ?? holding.id;
        navigate(`/holdings/${encodeURIComponent(navSymbol)}`, { state: { holding } });
      };

      const isManual = holding.instrument?.quoteMode === "MANUAL";
      const content = (
        <div className="flex items-center">
          <TickerAvatar
            symbol={avatarSymbol}
            exchangeMic={holding.instrument?.exchangeMic}
            instrumentType={holding.instrument?.instrumentType}
            assetId={holding.instrument?.id}
            className="me-2 h-8 w-8"
          />
          <div className="flex flex-col">
            <div className="flex items-center gap-1.5">
              <bdi className="font-semibold">{displaySymbol}</bdi>
              {isManual && !isCash && (
                <Badge variant="secondary" className="text-2xs h-4 px-1 py-0">
                  {t("holdings:manual")}
                </Badge>
              )}
              {isClosed && (
                <Badge variant="outline" className="text-2xs h-4 px-1 py-0">
                  {t("holdings:closed")}
                </Badge>
              )}
            </div>
            {/* Provider names read in their own direction: "Apple Inc." keeps its period
                at the end and a clipped name its start; RTL pages keep it on the right. */}
            <span dir="auto" className="text-muted-foreground line-clamp-1 text-xs rtl:text-right">
              {optionSubtitle ??
                (isCash ? t("holdings:cash_balance") : holding.instrument?.name) ??
                null}
            </span>
          </div>
        </div>
      );

      return isCash ? (
        <button
          ref={(element) => registerCashTrigger(holding.localCurrency, element)}
          type="button"
          className="focus-visible:ring-ring -m-1 cursor-pointer rounded p-1 text-start outline-none focus-visible:ring-2"
          aria-label={t("holdings:details_for", {
            name: t("holdings:cash_with_currency", { currency: holding.localCurrency }),
          })}
          onClick={() => onCashClick(holding)}
        >
          {content}
        </button>
      ) : (
        <div className="-m-1 cursor-pointer p-1" onClick={handleNavigate}>
          {content}
        </div>
      );
    },
    sortingFn: (rowA, rowB) => {
      const symbolA = rowA.original.instrument?.symbol ?? rowA.original.id;
      const symbolB = rowB.original.instrument?.symbol ?? rowB.original.id;
      return symbolA.localeCompare(symbolB);
    },
    filterFn: (row, _columnId, filterValue) => {
      const holding = row.original;
      const searchTerm = filterValue as string;
      const lowerSearch = searchTerm.toLowerCase();
      const nameMatch = holding.instrument?.name?.toLowerCase().includes(lowerSearch);
      const symbolMatch = holding.instrument?.symbol?.toLowerCase().includes(lowerSearch);
      const idMatch = holding.id.toLowerCase().includes(lowerSearch);
      // Also match on the underlying symbol for options
      const parsed = parseOccSymbol(holding.instrument?.symbol ?? "");
      const underlyingMatch = parsed?.underlying.toLowerCase().includes(lowerSearch);
      return !!(symbolMatch || nameMatch || idMatch || underlyingMatch);
    },
    footer: () => <span className="font-medium">{t("holdings:total")}</span>,
    enableHiding: false,
  },
  {
    id: "closedCostBasis",
    accessorFn: (row) => getDisposedCostBasis(row)?.base ?? undefined,
    sortUndefined: "last",
    footer: totalsFooter((row) => getDisposedCostBasis(row)?.base, { baseCurrency, isHidden }),
    enableHiding: true,
    header: ({ column }) => (
      <DataTableColumnHeader
        className="justify-end text-end"
        column={column}
        title={t("holdings:cost_basis")}
      />
    ),
    meta: {
      label: t("holdings:cost_basis"),
    },
    cell: ({ row }) => {
      const holding = row.original;
      const costBasis = getDisposedCostBasis(holding);
      if (costBasis == null) {
        return <div className="text-muted-foreground px-4 text-end">—</div>;
      }

      const value = showConvertedValues ? costBasis.base : costBasis.local;
      const currency = showConvertedValues ? holding.baseCurrency : holding.localCurrency;
      return (
        <div className="flex min-h-10 flex-col items-end justify-center px-4">
          <AmountDisplay value={value} currency={currency} isHidden={isHidden} />
          <div className="text-muted-foreground text-xs">{currency}</div>
        </div>
      );
    },
    sortingFn: (rowA, rowB) =>
      (getDisposedCostBasis(rowA.original)?.base ?? 0) -
      (getDisposedCostBasis(rowB.original)?.base ?? 0),
  },
  {
    id: "saleProceeds",
    accessorFn: (row) => getClosingCashFlow(row)?.base ?? undefined,
    sortUndefined: "last",
    footer: totalsFooter((row) => getClosingCashFlow(row)?.base, { baseCurrency, isHidden }),
    enableHiding: true,
    header: ({ column }) => (
      <DataTableColumnHeader
        className="justify-end text-end"
        column={column}
        title={t("holdings:closing_cash_flow")}
      />
    ),
    meta: {
      label: t("holdings:closing_cash_flow"),
    },
    cell: ({ row }) => {
      const holding = row.original;
      const cashFlow = getClosingCashFlow(holding);
      if (cashFlow == null) {
        return <div className="text-muted-foreground px-4 text-end">—</div>;
      }

      const value = showConvertedValues ? cashFlow.base : cashFlow.local;
      const currency = showConvertedValues ? holding.baseCurrency : holding.localCurrency;
      return (
        <div className="flex min-h-10 flex-col items-end justify-center px-4">
          <AmountDisplay value={value} currency={currency} isHidden={isHidden} />
          <div className="text-muted-foreground text-xs">{currency}</div>
        </div>
      );
    },
    sortingFn: (rowA, rowB) =>
      (getClosingCashFlow(rowA.original)?.base ?? 0) -
      (getClosingCashFlow(rowB.original)?.base ?? 0),
  },
  {
    id: "closedRealizedPnl",
    accessorFn: (row) => row.realizedGain?.base ?? undefined,
    sortUndefined: "last",
    footer: totalsFooter((row) => row.realizedGain?.base, {
      baseCurrency,
      isHidden,
      colorFormat: true,
    }),
    enableHiding: true,
    header: ({ column }) => (
      <DataTableColumnHeader
        className="justify-end text-end"
        column={column}
        title={t("holdings:realized_pnl")}
      />
    ),
    meta: {
      label: t("holdings:realized_pnl"),
    },
    cell: ({ row }) => {
      const holding = row.original;
      if (holding.realizedGain == null) {
        return <div className="text-muted-foreground px-4 text-end">—</div>;
      }

      const value = showConvertedValues ? holding.realizedGain.base : holding.realizedGain.local;
      const currency = showConvertedValues ? holding.baseCurrency : holding.localCurrency;
      return (
        <div className="flex min-h-10 flex-col items-end justify-center px-4">
          <AmountDisplay value={value} currency={currency} colorFormat={true} isHidden={isHidden} />
          <div className="text-muted-foreground text-xs">{currency}</div>
        </div>
      );
    },
    sortingFn: (rowA, rowB) =>
      (rowA.original.realizedGain?.base ?? 0) - (rowB.original.realizedGain?.base ?? 0),
  },
  {
    id: "realizedReturn",
    accessorFn: (row) => row.realizedGainPct ?? undefined,
    sortUndefined: "last",
    enableHiding: true,
    header: ({ column }) => (
      <DataTableColumnHeader
        className="justify-end text-end"
        column={column}
        title={t("holdings:realized_return")}
      />
    ),
    meta: {
      label: t("holdings:realized_return"),
    },
    cell: ({ row }) => {
      const holding = row.original;
      const percentage = showConvertedValues
        ? getBaseHoldingPerformancePercent(holding, "realizedGain")
        : holding.realizedGainPct;

      return (
        <div className="flex min-h-10 items-center justify-end px-4">
          {percentage == null ? (
            <span className="text-muted-foreground">—</span>
          ) : (
            <HoldingPerformancePercent
              variant="badge"
              className={PERCENT_BADGE}
              value={percentage}
            />
          )}
        </div>
      );
    },
    sortingFn: (rowA, rowB) => {
      const percentageA = showConvertedValues
        ? getBaseHoldingPerformancePercent(rowA.original, "realizedGain")
        : rowA.original.realizedGainPct;
      const percentageB = showConvertedValues
        ? getBaseHoldingPerformancePercent(rowB.original, "realizedGain")
        : rowB.original.realizedGainPct;
      return (percentageA ?? 0) - (percentageB ?? 0);
    },
  },
  {
    id: "symbolName",
    accessorFn: (row) => row.instrument?.name || row.id,
    meta: {
      label: t("holdings:symbol_name"),
    },
    enableHiding: false,
  },
  {
    id: "quantity",
    accessorKey: "quantity",
    enableHiding: true,
    header: ({ column }) => (
      <DataTableColumnHeader
        className="justify-end text-end"
        column={column}
        title={t("holdings:qty")}
      />
    ),
    meta: {
      label: t("common:quantity"),
    },
    cell: ({ row }) => {
      const holding = row.original;
      if (isCashHolding(holding)) {
        return <div className="text-muted-foreground px-4 text-end">—</div>;
      }

      const symbol = holding.instrument?.symbol ?? holding.id;
      const isOption = !!parseOccSymbol(symbol);
      const assetTypeKey = holding.instrument?.classifications?.assetType?.key ?? "";
      const isBond =
        assetTypeKey.startsWith("BOND_") ||
        assetTypeKey === "DEBT_SECURITY" ||
        assetTypeKey === "MONEY_MARKET_DEBT";
      const isEtfOrFund = assetTypeKey === "ETF" || assetTypeKey === "FUND_MUTUAL";
      return (
        <div className="flex min-h-10 flex-col items-end justify-center px-4">
          <QuantityDisplay value={holding.quantity} isHidden={isHidden} />
          <span className="text-muted-foreground text-xs">
            {isOption
              ? t("holdings:contracts")
              : isBond
                ? t("holdings:bonds")
                : isEtfOrFund
                  ? t("holdings:units")
                  : t("holdings:shares_label")}
          </span>
        </div>
      );
    },
    sortingFn: (rowA, rowB) => rowA.original.quantity - rowB.original.quantity,
  },
  {
    id: "marketPrice",
    accessorFn: (row) => row.price ?? undefined,
    sortUndefined: "last",
    enableHiding: true,
    enableSorting: true,
    header: ({ column }) => (
      <DataTableColumnHeader
        className="justify-end text-end"
        column={column}
        title={t("holdings:todays_price")}
      />
    ),
    meta: {
      label: t("holdings:todays_price"),
    },
    cell: ({ row }) => {
      const holding = row.original;
      if (isCashHolding(holding) || isClosedPosition(holding)) {
        return <div className="text-muted-foreground px-4 text-end">—</div>;
      }
      const price = holding.price ?? null;
      const currency = holding.localCurrency;
      return (
        <div className="flex min-h-10 flex-col items-end justify-center px-4">
          {price == null ? (
            <span className="text-muted-foreground">—</span>
          ) : (
            <PriceDisplay value={price} currency={currency} />
          )}
          <HoldingPerformancePercent
            variant="badge"
            className={PERCENT_BADGE}
            value={holding.dayChangePct}
          />
        </div>
      );
    },
  },
  {
    id: "avgPrice",
    accessorFn: (row) => getAveragePrice(row) ?? undefined,
    sortUndefined: "last",
    enableHiding: true,
    enableSorting: true,
    header: ({ column }) => (
      <DataTableColumnHeader
        className="justify-end text-end"
        column={column}
        title={t("holdings:avg_price")}
      />
    ),
    meta: {
      label: t("holdings:avg_price"),
    },
    cell: ({ row }) => {
      const averagePrice = getAveragePrice(row.original);

      return (
        <div className="flex min-h-10 flex-col items-end justify-center px-4">
          {averagePrice == null ? (
            <span className="text-muted-foreground">-</span>
          ) : (
            <PriceDisplay
              value={averagePrice}
              currency={row.original.localCurrency}
              isHidden={isHidden}
            />
          )}
          <div className="text-xs text-transparent">-</div>
        </div>
      );
    },
    sortingFn: (rowA, rowB) => {
      const valueA = getAveragePrice(rowA.original) ?? 0;
      const valueB = getAveragePrice(rowB.original) ?? 0;
      return valueA - valueB;
    },
  },
  {
    id: "bookValue",
    accessorFn: (row) => row.costBasis?.local ?? undefined,
    sortUndefined: "last",
    footer: totalsFooter(
      (row) => (isCashHolding(row) || isClosedPosition(row) ? 0 : row.costBasis?.base),
      { baseCurrency, isHidden },
    ),
    enableHiding: true,
    header: ({ column }) => (
      <DataTableColumnHeader
        className="justify-end"
        column={column}
        title={t("holdings:book_cost")}
      />
    ),
    meta: {
      label: t("holdings:book_cost"),
    },
    cell: ({ row }) => {
      const holding = row.original;
      if (isCashHolding(holding) || isClosedPosition(holding)) {
        return <div className="text-muted-foreground px-4 text-end">—</div>;
      }
      const value = holding.costBasis?.local ?? null;
      const currency = holding.localCurrency;

      return (
        <div className="flex min-h-10 flex-col items-end justify-center px-4">
          <AmountDisplay value={value} currency={currency} isHidden={isHidden} />
          <div className="text-xs text-transparent">-</div>
        </div>
      );
    },
    sortingFn: (rowA, rowB) => {
      const valueA = rowA.original.costBasis?.local ?? 0;
      const valueB = rowB.original.costBasis?.local ?? 0;
      return valueA - valueB;
    },
  },
  {
    id: "marketValue",
    accessorFn: (row) => row.marketValue.base ?? undefined,
    sortUndefined: "last",
    footer: totalsFooter((row) => (isClosedPosition(row) ? 0 : row.marketValue.base), {
      baseCurrency,
      isHidden,
    }),
    enableHiding: false,
    header: ({ column }) => (
      <DataTableColumnHeader
        className="justify-end"
        column={column}
        title={t("holdings:total_value")}
      />
    ),
    meta: {
      label: t("holdings:total_value"),
    },
    cell: ({ row }) => {
      const holding = row.original;
      if (isClosedPosition(holding)) {
        return (
          <div className="flex min-h-10 flex-col items-end justify-center px-4">
            <span className="text-muted-foreground">—</span>
            <span className="text-muted-foreground text-xs">{t("holdings:closed")}</span>
          </div>
        );
      }
      const { value, currency } = getDisplayValueAndCurrency(
        holding,
        holding.marketValue.base,
        showConvertedValues,
      );

      return (
        <div className="flex min-h-10 flex-col items-end justify-center px-4">
          <AmountDisplay value={value} currency={currency} isHidden={isHidden} />
          <div className="text-muted-foreground text-xs">{currency}</div>
        </div>
      );
    },
    sortingFn: (rowA, rowB) => {
      const holdingA = rowA.original;
      const holdingB = rowB.original;

      // Always sort by base currency value for consistency
      const valueA = holdingA.marketValue.base ?? 0;
      const valueB = holdingB.marketValue.base ?? 0;

      return valueA - valueB;
    },
  },
  {
    id: "weight",
    accessorFn: (row) => row.weight ?? undefined,
    sortUndefined: "last",
    footer: ({ table }) => {
      const total = sumOrNull(
        table
          .getFilteredRowModel()
          .rows.map((row) => (isClosedPosition(row.original) ? 0 : row.original.weight)),
      );
      return (
        <div className="flex min-h-10 flex-col items-end justify-center px-4">
          <span className="font-medium tabular-nums">
            {total == null ? "—" : formatting.formatPercent(total)}
          </span>
        </div>
      );
    },
    enableHiding: true,
    enableSorting: true,
    header: ({ column }) => (
      <DataTableColumnHeader
        className="justify-end text-end"
        column={column}
        title={t("holdings:weight")}
      />
    ),
    meta: {
      label: t("holdings:weight"),
    },
    cell: ({ row }) =>
      isClosedPosition(row.original) ? (
        <div className="text-muted-foreground px-4 text-end">—</div>
      ) : (
        <div className="flex min-h-10 flex-col items-end justify-center px-4">
          <span className="font-medium tabular-nums">
            {row.original.weight == null ? "—" : formatting.formatPercent(row.original.weight)}
          </span>
          <div className="text-xs text-transparent">-</div>
        </div>
      ),
    sortingFn: (rowA, rowB) => (rowA.original.weight ?? 0) - (rowB.original.weight ?? 0),
  },
  {
    id: "totalPnl",
    accessorFn: (row) => row.totalGain?.base ?? undefined,
    sortUndefined: "last",
    footer: totalsFooter((row) => (isCashHolding(row) ? 0 : row.totalGain?.base), {
      baseCurrency,
      isHidden,
      colorFormat: true,
    }),
    enableHiding: true,
    header: ({ column }) => (
      <DataTableColumnHeader
        className="justify-end"
        column={column}
        title={t("holdings:total_pnl")}
      />
    ),
    meta: {
      label: t("holdings:total_pnl"),
    },
    cell: ({ row }) => {
      const holding = row.original;
      if (isCashHolding(holding)) {
        return <div className="text-muted-foreground px-4 text-end">—</div>;
      }
      const value = showConvertedValues ? holding.totalGain?.base : holding.totalGain?.local;
      const currency = showConvertedValues ? holding.baseCurrency : holding.localCurrency;
      const percentage = showConvertedValues
        ? getBaseHoldingPerformancePercent(holding, "totalGain")
        : holding.totalGainPct;

      return (
        <div className="flex min-h-10 flex-col items-end justify-center px-4">
          <AmountDisplay value={value} currency={currency} colorFormat={true} isHidden={isHidden} />
          <HoldingPerformancePercent variant="badge" className={PERCENT_BADGE} value={percentage} />
        </div>
      );
    },
    sortingFn: (rowA, rowB) => {
      const holdingA = rowA.original;
      const holdingB = rowB.original;

      // Always sort by base currency value for consistency
      const valueA = holdingA.totalGain?.base ?? 0;
      const valueB = holdingB.totalGain?.base ?? 0;

      return valueA - valueB;
    },
  },
  {
    id: "totalReturn",
    accessorFn: (row) => row.totalReturn?.base ?? row.totalGain?.base ?? undefined,
    sortUndefined: "last",
    // Fall back to the gain only when there is no return at all: a return whose base is
    // null means its income or gain is unknown, and the gain alone would hide that.
    footer: totalsFooter(
      (row) =>
        isCashHolding(row) ? 0 : row.totalReturn ? row.totalReturn.base : row.totalGain?.base,
      { baseCurrency, isHidden, colorFormat: true },
    ),
    enableHiding: true,
    header: ({ column }) => (
      <DataTableColumnHeader
        className="justify-end"
        column={column}
        title={t("holdings:total_return")}
      />
    ),
    meta: {
      label: t("holdings:total_return"),
    },
    cell: ({ row }) => {
      const holding = row.original;
      if (isCashHolding(holding)) {
        return <div className="text-muted-foreground px-4 text-end">—</div>;
      }
      const value = showConvertedValues ? holding.totalReturn?.base : holding.totalReturn?.local;
      const currency = showConvertedValues ? holding.baseCurrency : holding.localCurrency;
      const percentage = showConvertedValues
        ? getBaseHoldingPerformancePercent(holding, "totalReturn")
        : holding.totalReturnPct;

      return (
        <div className="flex min-h-10 flex-col items-end justify-center px-4">
          <AmountDisplay value={value} currency={currency} colorFormat={true} isHidden={isHidden} />
          <HoldingPerformancePercent variant="badge" className={PERCENT_BADGE} value={percentage} />
        </div>
      );
    },
    sortingFn: (rowA, rowB) => {
      const valueA = rowA.original.totalReturn?.base ?? rowA.original.totalGain?.base ?? 0;
      const valueB = rowB.original.totalReturn?.base ?? rowB.original.totalGain?.base ?? 0;
      return valueA - valueB;
    },
  },
  {
    id: "dayPnl",
    accessorFn: (row) => row.dayChange?.base ?? undefined,
    sortUndefined: "last",
    footer: totalsFooter(
      (row) => (isCashHolding(row) || isClosedPosition(row) ? 0 : row.dayChange?.base),
      { baseCurrency, isHidden, colorFormat: true },
    ),
    enableHiding: true,
    header: ({ column }) => (
      <DataTableColumnHeader
        className="justify-end"
        column={column}
        title={t("holdings:day_pnl")}
      />
    ),
    meta: {
      label: t("holdings:day_pnl"),
    },
    cell: ({ row }) => {
      const holding = row.original;
      if (isCashHolding(holding) || isClosedPosition(holding)) {
        return <div className="text-muted-foreground px-4 text-end">—</div>;
      }
      const value = showConvertedValues ? holding.dayChange?.base : holding.dayChange?.local;
      const currency = showConvertedValues ? holding.baseCurrency : holding.localCurrency;

      return (
        <div className="flex min-h-10 flex-col items-end justify-center px-4">
          <AmountDisplay value={value} currency={currency} colorFormat={true} isHidden={isHidden} />
          <GainPercent
            variant="badge"
            className={PERCENT_BADGE}
            value={holding.dayChangePct || 0}
          />
        </div>
      );
    },
    sortingFn: (rowA, rowB) => {
      const valueA = rowA.original.dayChange?.base ?? 0;
      const valueB = rowB.original.dayChange?.base ?? 0;
      return valueA - valueB;
    },
  },
  {
    id: "unrealizedPnl",
    accessorFn: (row) => row.unrealizedGain?.base ?? undefined,
    sortUndefined: "last",
    footer: totalsFooter(
      (row) => (isCashHolding(row) || isClosedPosition(row) ? 0 : row.unrealizedGain?.base),
      { baseCurrency, isHidden, colorFormat: true },
    ),
    enableHiding: true,
    header: ({ column }) => (
      <DataTableColumnHeader
        className="justify-end"
        column={column}
        title={t("holdings:unrealized_pnl")}
      />
    ),
    meta: {
      label: t("holdings:unrealized_pnl"),
    },
    cell: ({ row }) => {
      const holding = row.original;
      if (isCashHolding(holding) || isClosedPosition(holding)) {
        return <div className="text-muted-foreground px-4 text-end">—</div>;
      }
      const value = showConvertedValues
        ? holding.unrealizedGain?.base
        : holding.unrealizedGain?.local;
      const currency = showConvertedValues ? holding.baseCurrency : holding.localCurrency;
      const percentage = showConvertedValues
        ? getBaseHoldingPerformancePercent(holding, "unrealizedGain")
        : holding.unrealizedGainPct;

      return (
        <div className="flex min-h-10 flex-col items-end justify-center px-4">
          <AmountDisplay value={value} currency={currency} colorFormat={true} isHidden={isHidden} />
          <HoldingPerformancePercent variant="badge" className={PERCENT_BADGE} value={percentage} />
        </div>
      );
    },
    sortingFn: (rowA, rowB) => {
      const valueA = rowA.original.unrealizedGain?.base ?? 0;
      const valueB = rowB.original.unrealizedGain?.base ?? 0;
      return valueA - valueB;
    },
  },
  {
    id: "realizedPnl",
    accessorFn: (row) => row.realizedGain?.base ?? undefined,
    sortUndefined: "last",
    footer: totalsFooter((row) => (isCashHolding(row) ? 0 : row.realizedGain?.base), {
      baseCurrency,
      isHidden,
      colorFormat: true,
    }),
    enableHiding: true,
    header: ({ column }) => (
      <DataTableColumnHeader
        className="justify-end"
        column={column}
        title={t("holdings:realized_pnl")}
      />
    ),
    meta: {
      label: t("holdings:realized_pnl"),
    },
    cell: ({ row }) => {
      const holding = row.original;
      if (isCashHolding(holding)) {
        return <div className="text-muted-foreground px-4 text-end">—</div>;
      }
      const value = showConvertedValues
        ? (holding.realizedGain?.base ?? 0)
        : (holding.realizedGain?.local ?? 0);
      const currency = showConvertedValues ? holding.baseCurrency : holding.localCurrency;
      const percentage = showConvertedValues
        ? getBaseHoldingPerformancePercent(holding, "realizedGain")
        : holding.realizedGainPct;

      return (
        <div className="flex min-h-10 flex-col items-end justify-center px-4">
          <AmountDisplay value={value} currency={currency} colorFormat={true} isHidden={isHidden} />
          <HoldingPerformancePercent variant="badge" className={PERCENT_BADGE} value={percentage} />
        </div>
      );
    },
    sortingFn: (rowA, rowB) => {
      const valueA = rowA.original.realizedGain?.base ?? 0;
      const valueB = rowB.original.realizedGain?.base ?? 0;
      return valueA - valueB;
    },
  },
  {
    id: "income",
    accessorFn: (row) => row.income?.base ?? undefined,
    sortUndefined: "last",
    footer: totalsFooter((row) => (isCashHolding(row) ? 0 : row.income?.base), {
      baseCurrency,
      isHidden,
      colorFormat: true,
    }),
    enableHiding: true,
    header: ({ column }) => (
      <DataTableColumnHeader className="justify-end" column={column} title={t("holdings:income")} />
    ),
    meta: {
      label: t("holdings:income"),
    },
    cell: ({ row }) => {
      const holding = row.original;
      if (isCashHolding(holding)) {
        return <div className="text-muted-foreground px-4 text-end">—</div>;
      }
      const value = showConvertedValues
        ? (holding.income?.base ?? 0)
        : (holding.income?.local ?? 0);
      const currency = showConvertedValues ? holding.baseCurrency : holding.localCurrency;

      return (
        <div className="flex min-h-10 flex-col items-end justify-center px-4">
          <AmountDisplay value={value} currency={currency} colorFormat={true} isHidden={isHidden} />
          <div className="text-xs text-transparent">-</div>
        </div>
      );
    },
    sortingFn: (rowA, rowB) => {
      const valueA = rowA.original.income?.base ?? 0;
      const valueB = rowB.original.income?.base ?? 0;
      return valueA - valueB;
    },
  },
  {
    id: "holdingType",
    accessorFn: getHoldingTypeFilterValue,
    meta: {
      label: t("holdings:asset_type"),
    },
    header: ({ column }) => (
      <DataTableColumnHeader column={column} title={t("holdings:asset_type")} />
    ),
    cell: ({ row }) => {
      const option = getHoldingTypeFilterOption(row.original, t("holdings:cash"));
      if (!option) return null;

      return t(getHoldingTypeTranslationKey(option.value), {
        defaultValue: option.fallbackLabel,
      });
    },
    filterFn: (row, id, value: string[]) => {
      const holdingType = row.getValue<string | undefined>(id);
      return holdingType != null && value.includes(holdingType);
    },
  },
  {
    id: "currency",
    accessorKey: "localCurrency",
    header: ({ column }) => (
      <DataTableColumnHeader column={column} title={t("holdings:currency")} />
    ),
    meta: {
      label: t("holdings:currency"),
    },
    cell: ({ row }) => <div className="text-muted-foreground">{row.original.localCurrency}</div>,
    filterFn: (row, id, value) => {
      return value.includes(row.getValue(id));
    },
  },
  {
    id: "actions",
    enableHiding: false,
    header: () => null,
    cell: ({ row }) => {
      const holding = row.original;
      const hasInstrument = holding.holdingType !== HoldingType.CASH && !!holding.instrument;

      if (!hasInstrument) return null;

      const handleNavigate = () => {
        // Use instrument.id (asset ID) for navigation, not symbol (which may be stripped)
        const navSymbol = holding.instrument?.id ?? holding.id;
        navigate(`/holdings/${encodeURIComponent(navSymbol)}`, {
          state: { holding },
        });
      };

      return (
        <div className="flex items-center justify-end">
          <DropdownMenu>
            <DropdownMenuTrigger
              render={
                <Button
                  variant="ghost"
                  size="sm"
                  aria-label={t("common:actions_for", { name: holding.instrument?.symbol ?? "" })}
                  className={ROW_ACTIONS_TRIGGER}
                />
              }
            >
              <Icons.MoreVertical className="h-4 w-4" />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              {onClassify && (
                <DropdownMenuItem onClick={() => onClassify(holding)}>
                  <Icons.Tag className="me-2 h-4 w-4" />
                  {t("holdings:classify")}
                </DropdownMenuItem>
              )}
              <DropdownMenuItem onClick={handleNavigate}>
                <Icons.ChevronRight className="me-2 h-4 w-4 rtl:rotate-180" />
                {t("holdings:view_details")}
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      );
    },
  },
];
