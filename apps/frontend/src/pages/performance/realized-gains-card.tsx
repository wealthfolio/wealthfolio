import { HoldingsScopeNotice } from "@/components/holdings-scope-notice";
import { yearLabel } from "@/features/spending/lib/year-period";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { useIntersectionObserver } from "@/hooks/use-intersection-observer";
import { isHoldingsScopeReady } from "@/lib/holdings-scope";
import type { DateRange, RealizedSale, TrackedItem } from "@/lib/types";
import { cn } from "@/lib/utils";
import {
  AmountDisplay,
  Button,
  calendarDateFromLocalDate,
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
  Icons,
  QuantityDisplay,
  Skeleton,
  useAmountFormatting,
  useDateFormatting,
  useNumberFormatting,
} from "@wealthfolio/ui";
import { format } from "date-fns";
import { useId, useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { AccountPicker } from "./comparison-picker";
import { useRealizedSales } from "./hooks/use-realized-sales";
import {
  costBasisMethods,
  filterSales,
  isInBar,
  isSameFilter,
  realizedBars,
  realizedGroups,
  realizedTotals,
  type RealizedBar,
  type RealizedFilter,
  type RealizedGroup,
} from "./realized-gains";

/** The symbols the table starts with. */
const LATEST_GROUPS = 10;
/** A bar's share of its half of the chart, so it never touches the edge. */
const MAX_BAR = 92;

function Message({ children }: { children: ReactNode }) {
  return <div className="text-muted-foreground py-6 text-center text-sm">{children}</div>;
}

function Tile({
  label,
  children,
  isPressed,
  onToggle,
}: {
  label: string;
  children: ReactNode;
  isPressed?: boolean;
  /** Makes the tile a button that shows only its sales in the table. */
  onToggle?: () => void;
}) {
  const labelId = useId();
  return (
    <div
      className={cn(
        "bg-muted/50 relative flex flex-col gap-0.5 rounded-md px-3 py-2",
        onToggle && "hover:bg-muted transition-colors",
        isPressed && "bg-muted ring-foreground/25 ring-1",
      )}
    >
      {onToggle && (
        <button
          type="button"
          aria-labelledby={labelId}
          aria-pressed={isPressed}
          onClick={onToggle}
          className="focus-visible:ring-ring/50 absolute inset-0 cursor-pointer rounded-md outline-none focus-visible:ring-2"
        />
      )}
      <dt id={labelId} className="text-muted-foreground text-xs">
        {label}
      </dt>
      <dd className="text-base font-medium tabular-nums sm:text-lg">{children}</dd>
    </div>
  );
}

function SalesCount({ count }: { count: number }) {
  const { t } = useTranslation();
  const { formatDecimal } = useNumberFormatting();
  return (
    <span className="text-muted-foreground block text-xs font-normal">
      {t("performance:realized.sales_count", { number: formatDecimal(count) })}
    </span>
  );
}

function Gain({ value, currency }: { value: number | null | undefined; currency: string }) {
  const { isBalanceHidden } = useBalancePrivacy();
  return (
    <AmountDisplay
      value={value}
      currency={currency}
      isHidden={isBalanceHidden}
      colorFormat={value !== 0}
    />
  );
}

function Amount({ value, currency }: { value: number | null | undefined; currency: string }) {
  const { isBalanceHidden } = useBalancePrivacy();
  return <AmountDisplay value={value} currency={currency} isHidden={isBalanceHidden} />;
}

function useBarLabel() {
  const formatting = useDateFormatting();
  return (bar: RealizedBar, style: "short" | "long") =>
    bar.month == null
      ? yearLabel(bar.year, formatting)
      : formatting.formatCalendarDate(
          { year: bar.year, month: bar.month, day: 1 },
          style === "long"
            ? { calendar: "gregory", month: "short", year: "numeric" }
            : { calendar: "gregory", month: "short" },
        );
}

/**
 * Gains above the line and losses below it, one bar a month or a year. A bar
 * with sales is a button that shows only them in the table.
 */
function RealizedBars({
  bars,
  sales,
  currency,
  selected,
  onSelect,
}: {
  bars: RealizedBar[];
  sales: RealizedSale[];
  currency: string;
  selected: Pick<RealizedBar, "year" | "month"> | null;
  onSelect: (bar: RealizedBar) => void;
}) {
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  const { formatAmount } = useAmountFormatting();
  const label = useBarLabel();
  const scale = Math.max(...bars.map((bar) => Math.abs(bar.gain)));
  const isCrowded = bars.length > 12;
  const isSelected = (bar: RealizedBar) =>
    selected != null && bar.year === selected.year && bar.month === selected.month;
  return (
    <figure className="flex flex-col gap-1">
      <figcaption className="text-muted-foreground text-xs">
        {bars[0]?.month == null
          ? t("performance:realized.by_year")
          : t("performance:realized.by_month")}
      </figcaption>
      <ul className="flex h-28 items-stretch gap-0.5">
        {bars.map((bar, index) => {
          const size = scale > 0 ? Math.abs(bar.gain) / scale : 0;
          const text = `${label(bar, "long")}: ${isBalanceHidden ? "••••" : formatAmount(bar.gain, currency)}`;
          const hasSales = sales.some((sale) => isInBar(sale, bar));
          return (
            <li key={index} className="relative flex-1" title={text}>
              {hasSales ? (
                <button
                  type="button"
                  aria-pressed={isSelected(bar)}
                  onClick={() => onSelect(bar)}
                  className={cn(
                    "focus-visible:ring-ring/50 hover:bg-muted absolute inset-0 cursor-pointer rounded-xs outline-none focus-visible:ring-2",
                    isSelected(bar) && "bg-muted",
                  )}
                >
                  <span className="sr-only">{text}</span>
                </button>
              ) : (
                <span className="sr-only">{text}</span>
              )}
              <div
                className="bg-border pointer-events-none absolute inset-x-0 top-1/2 h-px"
                aria-hidden="true"
              />
              {size > 0 && (
                <div
                  aria-hidden="true"
                  data-testid="realized-bar"
                  className={cn(
                    "pointer-events-none absolute inset-x-[18%] min-h-px transition-opacity",
                    bar.gain > 0
                      ? "bg-gain bottom-1/2 rounded-t-xs"
                      : "bg-loss top-1/2 rounded-b-xs",
                    selected && !isSelected(bar) && "opacity-35",
                  )}
                  style={{ height: `${(size * MAX_BAR) / 2}%` }}
                />
              )}
            </li>
          );
        })}
      </ul>
      <div className="text-muted-foreground text-2xs flex gap-0.5 tabular-nums" aria-hidden="true">
        {bars.map((bar, index) => (
          <span
            key={index}
            className={cn(
              "flex-1 truncate text-center",
              isCrowded && index % 2 === 1 && "max-sm:invisible",
            )}
          >
            {label(bar, "short")}
          </span>
        ))}
      </div>
    </figure>
  );
}

function kindLabel(sale: RealizedSale, t: ReturnType<typeof useTranslation>["t"]): string | null {
  switch (sale.kind) {
    case "BUY":
    case "TRANSFER_IN":
      return t("performance:realized.kind_short_cover");
    case "OPTION_EXPIRY":
      return t("performance:realized.kind_option_expiry");
    case "RETURN_OF_CAPITAL":
      return t("performance:realized.kind_return_of_capital");
    default:
      return null;
  }
}

function GroupRows({ group, currency }: { group: RealizedGroup; currency: string }) {
  const { t } = useTranslation();
  const { formatCalendarDate } = useDateFormatting();
  const { formatDecimal } = useNumberFormatting();
  const { isBalanceHidden } = useBalancePrivacy();
  const [isOpen, setIsOpen] = useState(false);
  return (
    <>
      <tr className="border-b">
        <th scope="row" className="py-1.5 pe-2 text-start font-medium">
          <button
            type="button"
            aria-expanded={isOpen}
            onClick={() => setIsOpen(!isOpen)}
            className="focus-visible:ring-ring/50 inline-flex max-w-full cursor-pointer items-center gap-1 rounded-sm outline-none focus-visible:ring-2"
          >
            <Icons.ChevronRight
              aria-hidden="true"
              className={cn(
                "text-muted-foreground size-3.5 shrink-0 transition-transform rtl:rotate-180",
                isOpen && "rotate-90 rtl:rotate-90",
              )}
            />
            <span className="truncate" title={group.name ?? undefined}>
              {group.label}
            </span>
          </button>
        </th>
        <td className="hidden px-2 text-end sm:table-cell">{formatDecimal(group.sales.length)}</td>
        <td className="hidden px-2 text-end sm:table-cell">
          <Amount value={group.costBasis} currency={currency} />
        </td>
        <td className="px-2 text-end">
          <Amount value={group.proceeds} currency={currency} />
        </td>
        <td className="ps-2 text-end">
          <Gain value={group.realizedGain} currency={currency} />
        </td>
      </tr>
      {isOpen &&
        group.sales.map((sale) => {
          const kind = kindLabel(sale, t);
          return (
            <tr
              key={sale.activityId}
              className="bg-muted/40 text-muted-foreground border-b text-xs"
            >
              <td className="py-1.5 ps-5 pe-2">
                {`${formatCalendarDate(sale.date)} · `}
                <QuantityDisplay value={sale.quantity} isHidden={isBalanceHidden} />
                {kind && ` · ${kind}`}
              </td>
              <td className="hidden sm:table-cell" />
              <td className="hidden px-2 text-end sm:table-cell">
                <Amount value={sale.costBasis} currency={currency} />
              </td>
              <td className="px-2 text-end">
                <Amount value={sale.proceeds} currency={currency} />
              </td>
              <td className="ps-2 text-end">
                <Gain value={sale.realizedGain} currency={currency} />
              </td>
            </tr>
          );
        })}
    </>
  );
}

function RealizedTable({ groups, currency }: { groups: RealizedGroup[]; currency: string }) {
  const { t } = useTranslation();
  const [showsAll, setShowsAll] = useState(false);
  const visible = showsAll ? groups : groups.slice(0, LATEST_GROUPS);
  return (
    <div className="flex flex-col gap-1">
      <div className="overflow-x-auto">
        <table className="w-full text-sm whitespace-nowrap tabular-nums">
          <caption className="sr-only">{t("performance:realized.by_symbol")}</caption>
          <thead className="text-muted-foreground text-xs">
            <tr className="border-b">
              <th scope="col" className="py-1.5 pe-2 text-start font-normal">
                {t("performance:realized.symbol")}
              </th>
              <th scope="col" className="hidden px-2 text-end font-normal sm:table-cell">
                {t("performance:realized.sales")}
              </th>
              <th scope="col" className="hidden px-2 text-end font-normal sm:table-cell">
                {t("performance:realized.cost")}
              </th>
              <th scope="col" className="px-2 text-end font-normal">
                {t("performance:realized.proceeds")}
              </th>
              <th scope="col" className="ps-2 text-end font-normal">
                {t("performance:realized.gain")}
              </th>
            </tr>
          </thead>
          <tbody>
            {visible.map((group) => (
              <GroupRows key={group.assetId} group={group} currency={currency} />
            ))}
          </tbody>
        </table>
      </div>
      {groups.length > LATEST_GROUPS && (
        <Button
          size="sm"
          variant="ghost"
          aria-expanded={showsAll}
          className="self-center"
          onClick={() => setShowsAll(!showsAll)}
        >
          {showsAll
            ? t("performance:series_table.show_less")
            : t("performance:series_table.show_all", { count: groups.length })}
        </Button>
      )}
    </div>
  );
}

function MethodNote({ sales }: { sales: RealizedSale[] }) {
  const { t } = useTranslation();
  const methods = costBasisMethods(sales);
  if (methods.length !== 1) return <>{t("performance:realized.method_mixed")}</>;
  const method = methods[0];
  return (
    <>
      {t("performance:realized.method_one", {
        method: t(`settings:accounts.form_cost_basis_method_${method.toLowerCase()}`, {
          defaultValue: method,
        }),
      })}
    </>
  );
}

function RealizedGainsContent({
  item,
  dateRange,
  today,
}: {
  item: TrackedItem;
  dateRange: DateRange | undefined;
  today: string;
}) {
  const { t } = useTranslation();
  const barLabel = useBarLabel();
  const { data, isError, refetch } = useRealizedSales({ item, dateRange, enabled: true });
  const sales = data?.sales;
  const start = dateRange?.from ? format(dateRange.from, "yyyy-MM-dd") : undefined;
  const end = dateRange?.to ? format(dateRange.to, "yyyy-MM-dd") : today;
  const [filter, setFilter] = useState<RealizedFilter | null>(null);
  // A refresh can take away a pick's last sale: the pick ends there, so the
  // table shows every sale and a later refresh doesn't bring the pick back.
  if (filter && sales && filterSales(sales, filter).length === 0) setFilter(null);
  const toggle = (next: RealizedFilter) => setFilter(isSameFilter(filter, next) ? null : next);
  const totals = useMemo(() => (sales ? realizedTotals(sales) : null), [sales]);
  const groups = useMemo(
    () => (sales ? realizedGroups(filterSales(sales, filter)) : []),
    [sales, filter],
  );
  const bars = useMemo(
    () => (sales ? realizedBars(sales, { start, end }) : []),
    [sales, start, end],
  );

  if (isError) {
    return (
      <Message>
        <p>{t("performance:realized.error")}</p>
        <Button size="sm" variant="outline" className="mt-3" onClick={() => void refetch()}>
          {t("performance:retry")}
        </Button>
      </Message>
    );
  }
  if (!data || !totals) return <Skeleton className="h-40 w-full" />;
  const currency = data.currency;
  const holdingsNote = data.holdingsAccountCount > 0 && (
    <p className="text-muted-foreground text-xs">{t("performance:realized.holdings_note")}</p>
  );
  // As on Holdings: an account never calculated, or that failed, may be missing sales.
  const isComplete = isHoldingsScopeReady(data.incompleteAccounts);
  const notice = (
    <HoldingsScopeNotice isComplete={isComplete} incompleteAccounts={data.incompleteAccounts} />
  );
  if (data.sales.length === 0) {
    if (!isComplete) return notice;
    return (
      <Message>
        <p>{t("performance:realized.empty")}</p>
        {holdingsNote && <div className="mt-1">{holdingsNote}</div>}
      </Message>
    );
  }
  return (
    <div className="flex flex-col gap-4">
      {notice}
      <dl className="grid grid-cols-2 gap-2 lg:grid-cols-4">
        <Tile label={t("performance:realized.realized_gain")}>
          <Gain value={totals.gain} currency={currency} />
        </Tile>
        <Tile
          label={t("performance:realized.sold_at_gain")}
          isPressed={filter?.kind === "gain"}
          onToggle={totals.gainCount > 0 ? () => toggle({ kind: "gain" }) : undefined}
        >
          <Gain value={totals.gainAmount} currency={currency} />
          <SalesCount count={totals.gainCount} />
        </Tile>
        <Tile
          label={t("performance:realized.sold_at_loss")}
          isPressed={filter?.kind === "loss"}
          onToggle={totals.lossCount > 0 ? () => toggle({ kind: "loss" }) : undefined}
        >
          <Gain value={totals.lossAmount} currency={currency} />
          <SalesCount count={totals.lossCount} />
        </Tile>
        <Tile label={t("performance:realized.proceeds")}>
          <Amount value={totals.proceeds} currency={currency} />
        </Tile>
      </dl>
      <RealizedBars
        bars={bars}
        sales={data.sales}
        currency={currency}
        selected={filter?.kind === "bar" ? filter : null}
        onSelect={(bar) => toggle({ kind: "bar", year: bar.year, month: bar.month })}
      />
      {filter && (
        <div className="flex flex-wrap items-center gap-x-2 text-xs" role="status">
          <span className="text-muted-foreground">
            {filter.kind === "gain"
              ? t("performance:realized.showing_gains")
              : filter.kind === "loss"
                ? t("performance:realized.showing_losses")
                : t("performance:realized.showing_period", {
                    period: barLabel({ ...filter, gain: 0 }, "long"),
                  })}
          </span>
          {filter.kind === "bar" && (
            // A tap shows no tooltip, so the picked bar's amount is told here.
            <span className="font-medium tabular-nums">
              <Gain
                value={
                  bars.find((bar) => bar.year === filter.year && bar.month === filter.month)?.gain
                }
                currency={currency}
              />
            </span>
          )}
          <Button size="xs" variant="ghost" onClick={() => setFilter(null)}>
            <Icons.Close className="size-3" aria-hidden="true" />
            {t("performance:realized.show_all_sales")}
          </Button>
        </div>
      )}
      <RealizedTable groups={groups} currency={currency} />
      <p className="text-muted-foreground text-xs">
        <MethodNote sales={data.sales} />
      </p>
      {totals.unknownCount > 0 && (
        <p className="text-muted-foreground text-xs">
          {t("performance:realized.unknown_note", { currency })}
        </p>
      )}
      {holdingsNote}
    </div>
  );
}

/**
 * An account's or portfolio's sales in the page's period, from the lots each
 * sale closed. It asks for them the first time it comes near the visible part
 * of its page.
 */
export function RealizedGains({
  item,
  dateRange,
  today,
}: {
  item: TrackedItem;
  dateRange: DateRange | undefined;
  today: string;
}) {
  const { t } = useTranslation();
  const [isNear, setIsNear] = useState(false);
  const nearRef = useIntersectionObserver(() => setIsNear(true), {
    enabled: !isNear,
    rootMargin: "200px",
  });
  let content: ReactNode;
  if (item.type === "symbol") {
    content = <Message>{t("performance:realized.select_account")}</Message>;
  } else if (!isNear) {
    content = <Skeleton className="h-40 w-full" />;
  } else {
    // Another item or period starts from its own data and with nothing picked.
    const period = `${dateRange?.from?.getTime() ?? ""}/${dateRange?.to?.getTime() ?? ""}`;
    content = (
      <RealizedGainsContent
        key={`${item.id}/${period}`}
        item={item}
        dateRange={dateRange}
        today={today}
      />
    );
  }
  return <div ref={nearRef}>{content}</div>;
}

function PeriodText({ dateRange }: { dateRange: DateRange | undefined }) {
  const { t } = useTranslation();
  const { formatCalendarDateRange } = useDateFormatting();
  if (!dateRange?.from || !dateRange.to) return <>{t("performance:realized.all_time")}</>;
  return (
    <>
      {formatCalendarDateRange(
        calendarDateFromLocalDate(dateRange.from),
        calendarDateFromLocalDate(dateRange.to),
      )}
    </>
  );
}

interface RealizedGainsCardProps {
  /** The card element's id, so the page can scroll a new card into view. */
  id?: string;
  item: TrackedItem;
  onItemChange: (item: TrackedItem) => void;
  /** The page's period; none means all time. */
  dateRange: DateRange | undefined;
  /** The person's current day, as an ISO date. */
  today: string;
  isMobile: boolean;
  /** The card's menu: duplicate, move, remove. */
  actions?: ReactNode;
  /** A saved account may have been deleted: while the accounts load, nothing is asked for. */
  isAccountsPending?: boolean;
}

/** A card of one account's or portfolio's realized gains in the page's period. */
export function RealizedGainsCard({
  id,
  item,
  onItemChange,
  dateRange,
  today,
  isMobile,
  actions,
  isAccountsPending = false,
}: RealizedGainsCardProps) {
  const { t } = useTranslation();
  return (
    <Card id={id} className="flex scroll-mt-20 flex-col">
      <CardHeader className={cn("gap-0.5", isMobile ? "px-3 pt-3 pb-2" : "px-6 pt-5 pb-3")}>
        <div className="flex items-start justify-between gap-3">
          <div className="min-w-0">
            <CardTitle className={cn("text-lg sm:text-xl", isMobile && "text-base")}>
              <AccountPicker
                item={item}
                onSelect={onItemChange}
                isMobile={isMobile}
                description={t("performance:realized.select_account")}
              />
            </CardTitle>
            <CardDescription className="mt-0.5 text-xs sm:text-sm">
              {`${t("performance:realized.title")} · `}
              <PeriodText dateRange={dateRange} />
            </CardDescription>
          </div>
          {actions && <div className="flex shrink-0 items-center gap-1.5">{actions}</div>}
        </div>
      </CardHeader>
      <CardContent className={cn(isMobile ? "px-3 pb-3" : "px-4 pb-5 sm:px-6")}>
        {isAccountsPending ? (
          <Skeleton className="h-40 w-full" />
        ) : (
          <RealizedGains item={item} dateRange={dateRange} today={today} />
        )}
      </CardContent>
    </Card>
  );
}
