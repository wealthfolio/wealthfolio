import { DashboardCard } from "@/components/dashboard-card";
import {
  DashboardSectionLink,
  dashboardListClassName,
  dashboardRowClassName,
} from "@/components/dashboard-section";
import { HoldingPerformanceHint } from "@/components/holding-performance-hint";
import { HoldingPerformancePercent } from "@/components/holding-performance-percent";
import { TickerAvatar } from "@/components/ticker-avatar";
import { ViewMenu, ViewMenuOptions, ViewMenuSeparator } from "@/components/view-menu";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { HoldingType, isAlternativeAssetKind } from "@/lib/constants";
import { presentHoldingPerformance, type HoldingPerformanceMode } from "@/lib/holding-performance";
import { formatOptionSubtitle, parseOccSymbol } from "@/lib/occ-symbol";
import { Holding } from "@/lib/types";
import { cn } from "@/lib/utils";
import {
  AmountDisplay,
  GainAmount,
  Icons,
  useAmountFormatting,
  useNumberFormatting,
  useDateFormatting,
} from "@wealthfolio/ui";
import { usePersistentState } from "@/hooks/use-persistent-state";
import {
  Item,
  ItemActions,
  ItemContent,
  ItemDescription,
  ItemSeparator,
  ItemTitle,
} from "@wealthfolio/ui/components/ui/item";
import { Skeleton } from "@wealthfolio/ui/components/ui/skeleton";
import { Fragment, useMemo } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

const MAX_DISPLAYED_HOLDINGS = 7;
const MAX_STACKED_AVATARS = 5;
const PERFORMANCE_MODE_KEY = "dashboard-holdings-widget-performance-mode";
const AMFI_PROVIDER_ID = "AMFI";
const MAX_FUND_INITIALS = 4;

interface SchemeFundLabels {
  name: string;
  initials?: string;
}

function getSchemeFundLabels({ instrument }: Holding): SchemeFundLabels | undefined {
  // The provider can also be selected for an exchange-listed asset in the editor.
  if (
    instrument?.preferredProvider !== AMFI_PROVIDER_ID ||
    instrument.exchangeMic ||
    !/^\d+$/.test(instrument.symbol)
  ) {
    return undefined;
  }
  const storedName = instrument.name ?? "";
  const name = storedName.trim();
  if (!name) return undefined;

  const [fundName] = storedName.split(" - ", 1);
  const initials: string[] = [];
  for (const [, letter] of fundName.matchAll(/(?:^|\s)(\p{L})/gu)) {
    const uppercase = letter.toUpperCase();
    // Keep one letter per word when uppercase expands, as with ß.
    initials.push(/^\p{L}$/u.test(uppercase) ? uppercase : letter);
    if (initials.length === MAX_FUND_INITIALS) break;
  }
  return { name, initials: initials.join("") || undefined };
}

interface TopHoldingsProps {
  holdings: Holding[];
  isLoading: boolean;
  baseCurrency: string;
}

interface HoldingRowProps {
  holding: Holding;
  baseCurrency: string;
  isHidden?: boolean;
  performanceMode: HoldingPerformanceMode;
  showName: boolean;
  to: string;
}

function HoldingRow({
  holding,
  baseCurrency,
  isHidden,
  performanceMode,
  showName,
  to,
}: HoldingRowProps) {
  const amountFormatting = useAmountFormatting();
  const dateFormatting = useDateFormatting();
  const formatting = useNumberFormatting();
  const { t } = useTranslation();
  const symbol = holding.instrument?.symbol ?? holding.id;
  const parsedOption = parseOccSymbol(symbol);
  const symbolLabel = parsedOption ? parsedOption.underlying : symbol.split(".")[0];
  const schemeFund = getSchemeFundLabels(holding);
  const title = (showName ? holding.instrument?.name?.trim() : schemeFund?.name) || symbolLabel;
  const subtitle = parsedOption
    ? formatOptionSubtitle(parsedOption, holding.instrument?.currency ?? holding.localCurrency, {
        ...amountFormatting,
        ...dateFormatting,
      })
    : t("dashboard:holdings.shares", {
        // Force the plural form when hidden so the label does not leak a quantity of exactly 1.
        count: isHidden ? 0 : (holding.quantity ?? 0),
        formatted: isHidden
          ? "••••"
          : formatting.formatDecimal(holding.quantity ?? 0, {
              maximumFractionDigits: 3,
            }),
      });
  const avatarSymbol = parsedOption ? parsedOption.underlying : symbol;
  const marketValue = holding.marketValue?.base;
  const { amount, percent, isFallback } = presentHoldingPerformance(
    holding,
    performanceMode,
    "base",
  );

  // An Item link: its padding and rounded corners carry the hover, and the negative
  // margin keeps the content on the card's padding.
  return (
    <Item
      size="sm"
      render={
        <Link
          to={to}
          aria-description={isFallback ? t("holdings:unrealized_only_hint") : undefined}
        />
      }
      className={cn(dashboardRowClassName, "gap-3")}
    >
      {/* Not in ItemMedia, which pins media to the top whenever a row has a description. */}
      <TickerAvatar
        symbol={avatarSymbol}
        exchangeMic={holding.instrument?.exchangeMic}
        instrumentType={holding.instrument?.instrumentType}
        assetId={holding.instrument?.id}
        fallbackLabel={schemeFund?.initials}
        className="size-9 shrink-0"
      />
      <ItemContent className="min-w-0 gap-1">
        <ItemTitle
          dir="auto"
          className="block w-full truncate text-base leading-tight font-medium tracking-tight rtl:text-right"
        >
          {title}
        </ItemTitle>
        <ItemDescription className="line-clamp-none truncate text-sm text-nowrap">
          {subtitle}
        </ItemDescription>
      </ItemContent>
      <ItemActions className="shrink-0 flex-col items-end gap-1">
        <AmountDisplay
          value={marketValue}
          currency={baseCurrency}
          isHidden={isHidden}
          className="text-base leading-tight font-semibold"
        />
        <HoldingPerformanceHint isFallback={isFallback} insideLink>
          <div className="flex items-center gap-2">
            <GainAmount
              value={amount}
              currency={baseCurrency}
              displayCurrency={false}
              className="text-sm"
            />
            {/* The badge variant draws light text; normal matches the amount beside it. */}
            <HoldingPerformancePercent
              value={percent}
              variant="badge"
              className="min-w-15 justify-center text-center text-sm font-normal"
            />
          </div>
        </HoldingPerformanceHint>
      </ItemActions>
    </Item>
  );
}

interface StackedAvatarsProps {
  holdings: Holding[];
  totalRemaining: number;
  to: string;
}

function StackedAvatars({ holdings, totalRemaining, to }: StackedAvatarsProps) {
  const { t } = useTranslation();
  const displayedHoldings = holdings.slice(0, MAX_STACKED_AVATARS);
  const extraCount = totalRemaining - displayedHoldings.length;

  return (
    <Item size="sm" render={<Link to={to} />} className={cn(dashboardRowClassName, "gap-2")}>
      <div className="flex items-center">
        {displayedHoldings.map((holding, index) => {
          const symbol = holding.instrument?.symbol ?? holding.id;
          const parsed = parseOccSymbol(symbol);
          const avatarSym = parsed ? parsed.underlying : symbol;
          return (
            <div
              key={holding.id}
              className={cn("relative", index > 0 && "-ms-1")}
              style={{ zIndex: displayedHoldings.length - index }}
            >
              <TickerAvatar
                symbol={avatarSym}
                exchangeMic={holding.instrument?.exchangeMic}
                instrumentType={holding.instrument?.instrumentType}
                assetId={holding.instrument?.id}
                // The previous avatar covers this one's edge, so a ticker is cut to two letters.
                fallbackLabel={
                  getSchemeFundLabels(holding)?.initials ?? [...avatarSym].slice(0, 2).join("")
                }
                className="bg-card ring-card size-8 ring-2"
              />
            </div>
          );
        })}
      </div>
      <span className="text-muted-foreground text-xs">
        {extraCount > 0
          ? t("dashboard:holdings.more_holdings", { count: totalRemaining })
          : t("dashboard:holdings.more", { count: totalRemaining })}
      </span>
      <Icons.ChevronRight className="text-muted-foreground ms-auto size-4 rtl:rotate-180" />
    </Item>
  );
}

function TopHoldingsSkeleton() {
  const { t } = useTranslation();
  return (
    <DashboardCard title={t("dashboard:holdings.title")} className={dashboardListClassName}>
      {Array.from({ length: 5 }).map((_, i) => (
        <div key={i} className="border-border border-b py-3 last:border-0">
          <div className="flex items-center justify-between">
            <div className="flex items-center gap-3">
              <Skeleton className="size-9 rounded-full" />
              <div className="flex flex-col gap-1.5">
                <Skeleton className="h-3.5 w-12" />
                <Skeleton className="h-3 w-16" />
              </div>
            </div>
            <div className="flex flex-col items-end gap-1.5">
              <Skeleton className="h-3.5 w-24" />
              <div className="flex items-center gap-2">
                <Skeleton className="h-3 w-16" />
                <Skeleton className="h-5 w-15 rounded-md" />
              </div>
            </div>
          </div>
        </div>
      ))}
    </DashboardCard>
  );
}

function TopHoldingsEmptyState() {
  const { t } = useTranslation();
  return (
    <DashboardCard title={t("dashboard:holdings.title")}>
      <div className="py-2 text-center">
        <p className="text-sm">{t("dashboard:holdings.no_holdings")}</p>
        <Link
          to="/activities/manage"
          className="text-muted-foreground hover:text-foreground mt-2 inline-flex items-center gap-1 text-xs underline-offset-4 hover:underline"
        >
          {t("dashboard:holdings.add_first_transaction")}
          <Icons.ChevronRight className="h-3 w-3 rtl:rotate-180" />
        </Link>
      </div>
    </DashboardCard>
  );
}

export function TopHoldings({ holdings, isLoading, baseCurrency }: TopHoldingsProps) {
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  const [performanceMode, setPerformanceMode] = usePersistentState<HoldingPerformanceMode>(
    PERFORMANCE_MODE_KEY,
    "pnl",
  );
  const [sortBy, setSortBy] = usePersistentState<"value" | "gain">(
    "holdings-widget-sort-by",
    "value",
  );
  const [displayMode, setDisplayMode] = usePersistentState<"symbol" | "name">(
    "holdings-widget-display-mode",
    "symbol",
  );

  // Filter out cash holdings and alternative assets, then sort by market value
  // Dashboard shows only investment holdings (securities, crypto, etc.)
  const sortedHoldings = useMemo(() => {
    return holdings
      .filter((h) => {
        // Exclude cash holdings
        if (h.holdingType === HoldingType.CASH) return false;
        // Exclude alternative assets (properties, vehicles, liabilities, etc.)
        if (h.assetKind && isAlternativeAssetKind(h.assetKind)) return false;
        return true;
      })
      .sort((a, b) => {
        if (sortBy === "gain") {
          const gainA = presentHoldingPerformance(a, performanceMode, "base").amount ?? 0;
          const gainB = presentHoldingPerformance(b, performanceMode, "base").amount ?? 0;
          return gainB - gainA;
        }
        return (b.marketValue?.base ?? 0) - (a.marketValue?.base ?? 0);
      });
  }, [holdings, sortBy, performanceMode]);

  // Show one extra holding directly rather than displaying "+1 more"
  const displayCount =
    sortedHoldings.length === MAX_DISPLAYED_HOLDINGS + 1
      ? MAX_DISPLAYED_HOLDINGS + 1
      : MAX_DISPLAYED_HOLDINGS;
  const topHoldings = sortedHoldings.slice(0, displayCount);
  const remainingHoldings = sortedHoldings.slice(displayCount);
  const hasRemainingHoldings = remainingHoldings.length > 0;

  if (isLoading) {
    return <TopHoldingsSkeleton />;
  }

  if (sortedHoldings.length === 0) {
    return <TopHoldingsEmptyState />;
  }

  return (
    <DashboardCard
      title={t("dashboard:holdings.title")}
      className={dashboardListClassName}
      action={
        <>
          <ViewMenu label={t("common:filter")}>
            <ViewMenuOptions
              title={t("dashboard:holdings.filter_show")}
              value={performanceMode}
              onChange={setPerformanceMode}
              options={[
                { value: "daily", label: t("dashboard:holdings.perf_daily_change") },
                { value: "unrealized", label: t("holdings:unrealized_pnl") },
                { value: "pnl", label: t("dashboard:holdings.perf_total_pnl") },
                { value: "return", label: t("dashboard:holdings.perf_total_return") },
              ]}
            />
            <ViewMenuSeparator />
            <ViewMenuOptions
              title={t("dashboard:holdings.filter_sort_by")}
              value={sortBy}
              onChange={setSortBy}
              options={[
                { value: "value", label: t("dashboard:holdings.sort_total_value") },
                { value: "gain", label: t("dashboard:holdings.sort_gain") },
              ]}
            />
            <ViewMenuSeparator />
            <ViewMenuOptions
              title={t("dashboard:holdings.filter_display")}
              value={displayMode}
              onChange={setDisplayMode}
              options={[
                { value: "symbol", label: t("dashboard:holdings.display_symbol") },
                { value: "name", label: t("dashboard:holdings.display_name") },
              ]}
            />
          </ViewMenu>
          <DashboardSectionLink to="/holdings">{t("dashboard:view_all")}</DashboardSectionLink>
        </>
      }
    >
      {topHoldings.map((holding, index) => {
        const assetId = holding.instrument?.id ?? holding.id;
        return (
          <Fragment key={holding.id}>
            {index > 0 && <ItemSeparator />}
            <HoldingRow
              holding={holding}
              baseCurrency={baseCurrency}
              isHidden={isBalanceHidden}
              performanceMode={performanceMode}
              showName={displayMode === "name"}
              to={`/holdings/${encodeURIComponent(assetId)}`}
            />
          </Fragment>
        );
      })}
      {hasRemainingHoldings && (
        <>
          <ItemSeparator />
          <StackedAvatars
            holdings={remainingHoldings}
            totalRemaining={remainingHoldings.length}
            to="/holdings"
          />
        </>
      )}
    </DashboardCard>
  );
}

export default TopHoldings;
