import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { usePersistentState } from "@/hooks/use-persistent-state";
import { cn } from "@/lib/utils";
import {
  AnimatedToggleGroup,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  useAmountFormatting,
  useIsMobile,
} from "@wealthfolio/ui";
import { useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { useTranslation } from "react-i18next";
import {
  barSegments,
  chartTicks,
  incomeSeries,
  type IncomeBar,
  type IncomeView,
} from "./income-bars";
import { useIncomeBarLabel } from "./use-income-bar-label";

function fill(color: string, isEstimated: boolean): CSSProperties {
  return isEstimated
    ? {
        backgroundImage: `repeating-linear-gradient(135deg, ${color} 0 1.5px, transparent 1.5px 5px)`,
        boxShadow: `inset 0 0 0 1px ${color}`,
      }
    : { backgroundColor: color };
}

function LegendItem({
  style,
  label,
  isShown = true,
  onToggle,
}: {
  style: CSSProperties;
  label: string;
  isShown?: boolean;
  /** Shows or hides what the item stands for. */
  onToggle?: () => void;
}) {
  const content = (
    <>
      <span
        aria-hidden="true"
        className={cn("size-3 shrink-0 rounded-[3px]", !isShown && "opacity-40")}
        style={style}
      />
      <bdi className={cn("truncate", !isShown && "line-through")}>{label}</bdi>
    </>
  );
  return (
    <li className="flex min-w-0 items-center gap-1.5">
      {onToggle ? (
        <button
          type="button"
          aria-pressed={isShown}
          onClick={onToggle}
          className="hover:text-foreground focus-visible:ring-ring/50 flex min-w-0 cursor-pointer items-center gap-1.5 rounded-sm outline-none focus-visible:ring-2"
        >
          {content}
        </button>
      ) : (
        content
      )}
    </li>
  );
}

/**
 * Income a month, or a year over a long period. What came in is solid, what
 * past payments suggest is striped; each bar is a button that opens its detail.
 */
export function IncomeChart({
  bars,
  endDate,
  cashIds,
  currency,
  selectedKey,
  onSelect,
  className,
}: {
  bars: IncomeBar[];
  /** The period's last day; bars after it are only expected. */
  endDate: string;
  /** Assets that stand for cash, named as in the table. */
  cashIds: ReadonlySet<string>;
  currency: string;
  /** The bar whose detail is open. */
  selectedKey: string | undefined;
  onSelect: (key: string) => void;
  className?: string;
}) {
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  const { formatAmount, formatCompactAmount } = useAmountFormatting();
  const label = useIncomeBarLabel();
  const [pickedView, setView] = useState<IncomeView>("total");
  const hasAccounts = useMemo(
    () => new Set(bars.flatMap((bar) => bar.items.map((item) => item.accountId))).size > 1,
    [bars],
  );
  const view = pickedView === "account" && !hasAccounts ? "total" : pickedView;
  const series = useMemo(() => (view === "total" ? [] : incomeSeries(bars, view)), [bars, view]);

  const byYear = bars[0]?.month === undefined;
  const isExpected = (bar: IncomeBar) => bar.key > endDate.slice(0, bar.key.length);
  // Beside what is expected, the year before would only repeat the bars before.
  const previous = (bar: IncomeBar) => (isExpected(bar) ? 0 : bar.previous);
  const hasPrevious = view === "total" && bars.some((bar) => previous(bar) > 0);
  const [isPreviousShown, setIsPreviousShown] = usePersistentState("income:show-previous", true);
  const showsPrevious = hasPrevious && isPreviousShown;
  const ticks = chartTicks(
    Math.max(
      0,
      ...bars.map((bar) =>
        Math.max(bar.received + bar.estimated, showsPrevious ? previous(bar) : 0),
      ),
    ),
  );
  // Months are too narrow to tap on a phone: a dozen fit, around the period's
  // last, and the others are a scroll away.
  const isMobile = useIsMobile();
  const scroller = useRef<HTMLDivElement>(null);
  const firstKey = bars[0]?.key;
  const pastCount = bars.filter((bar) => !isExpected(bar)).length;
  useLayoutEffect(() => {
    const element = scroller.current;
    if (!element) return;
    const start = (pastCount / bars.length) * element.scrollWidth - element.clientWidth / 2;
    element.scrollLeft = getComputedStyle(element).direction === "rtl" ? -start : start;
  }, [isMobile, firstKey, pastCount, bars.length]);
  const scale = ticks[ticks.length - 1] || 1;
  const height = (amount: number) => `${(Math.max(0, amount) / scale) * 100}%`;
  const hasEstimate = bars.some((bar) => bar.estimated > 0);
  const amountText = (amount: number) =>
    isBalanceHidden ? "••••" : formatAmount(amount, currency);
  const barText = (bar: IncomeBar) =>
    [
      label(bar, "long"),
      (bar.received > 0 || bar.estimated === 0) &&
        t("income:report.received_amount", { amount: amountText(bar.received) }),
      bar.estimated > 0 &&
        t("income:report.estimated_amount", { amount: amountText(bar.estimated) }),
    ]
      .filter(Boolean)
      .join(", ");
  // The years under the month letters, each as wide as its months.
  const years = byYear
    ? []
    : bars.reduce<{ bar: IncomeBar; count: number }[]>((groups, bar) => {
        const last = groups.at(-1);
        if (last?.bar.year === bar.year) last.count += 1;
        else groups.push({ bar, count: 1 });
        return groups;
      }, []);
  const views: { value: IncomeView; label: string }[] = [
    { value: "total", label: t("income:report.view_total") },
    { value: "holding", label: t("income:report.view_holding") },
    ...(hasAccounts ? [{ value: "account" as const, label: t("income:report.view_account") }] : []),
  ];

  return (
    <Card className={className}>
      <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-3 space-y-0 pb-4">
        <div>
          <CardTitle className="text-sm font-medium">
            {byYear ? t("income:report.by_year") : t("income:report.by_month")}
          </CardTitle>
          <p className="text-muted-foreground text-xs">{t("income:report.pick_a_bar")}</p>
        </div>
        <AnimatedToggleGroup
          variant="secondary"
          size="xs"
          items={views}
          value={view}
          onValueChange={setView}
        />
      </CardHeader>
      <CardContent className="flex flex-col gap-4">
        <div className="flex gap-2">
          <div
            aria-hidden="true"
            className="text-muted-foreground text-2xs relative h-55 w-10 shrink-0 text-end tabular-nums"
          >
            {ticks.map((tick) => (
              <span
                key={tick}
                className="absolute end-0 translate-y-1/2"
                style={{ bottom: height(tick) }}
              >
                {isBalanceHidden ? "••" : formatCompactAmount(tick, currency, false)}
              </span>
            ))}
          </div>
          <div
            ref={scroller}
            data-no-swipe-drag
            className="-mt-px min-w-0 flex-1 overflow-x-auto pt-px"
          >
            {/* Small screens limit every element to the width of the screen. */}
            <div
              className="max-md:**:max-w-none!"
              style={{ minWidth: isMobile && !byYear ? `${bars.length * 1.5}rem` : undefined }}
            >
              <div className="relative h-55">
                {ticks.map((tick) => (
                  <div
                    key={tick}
                    aria-hidden="true"
                    className={cn(
                      "border-border absolute inset-x-0 border-t",
                      tick > 0 && "border-dashed opacity-60",
                    )}
                    style={{ bottom: height(tick) }}
                  />
                ))}
                <ul className="absolute inset-0 flex">
                  {bars.map((bar) => (
                    <li key={bar.key} className="relative min-w-0 flex-1">
                      <button
                        type="button"
                        aria-haspopup="dialog"
                        aria-expanded={bar.key === selectedKey}
                        aria-label={barText(bar)}
                        title={barText(bar)}
                        onClick={() => onSelect(bar.key)}
                        className={cn(
                          "hover:bg-muted/60 focus-visible:ring-ring/50 absolute inset-0 flex cursor-pointer items-end justify-center gap-px rounded-t-md outline-none focus-visible:ring-2 sm:gap-0.5",
                          bar.key === selectedKey && "bg-muted",
                        )}
                      >
                        {showsPrevious && !isExpected(bar) && (
                          <span
                            data-testid="previous-bar"
                            className="w-[26%] max-w-6 rounded-t-xs"
                            style={{
                              height: height(bar.previous),
                              backgroundColor: "var(--chart-stone)",
                            }}
                          />
                        )}
                        <span className="flex h-full w-[44%] max-w-10 flex-col-reverse">
                          {barSegments(bar, view, series).map((segment, index) => (
                            <span
                              key={index}
                              data-testid={segment.isEstimated ? "estimated-bar" : "received-bar"}
                              className="min-h-px w-full last:rounded-t-xs"
                              style={{
                                height: height(segment.amount),
                                ...fill(segment.color, segment.isEstimated),
                              }}
                            />
                          ))}
                        </span>
                      </button>
                    </li>
                  ))}
                </ul>
              </div>
              <div aria-hidden="true" className="text-muted-foreground text-2xs flex pt-1.5">
                {bars.map((bar) => (
                  <span
                    key={bar.key}
                    className={cn(
                      "min-w-0 flex-1 text-center",
                      bar.key === selectedKey && "text-foreground font-semibold",
                    )}
                  >
                    <span className={cn(bars.length > 13 && "sm:max-lg:hidden", "max-sm:hidden")}>
                      {label(bar, bars.length > 26 ? "axis" : "short")}
                    </span>
                    <span className={cn(bars.length > 13 ? "lg:hidden" : "sm:hidden")}>
                      {label(bar, byYear && bars.length <= 8 ? "short" : "axis")}
                    </span>
                  </span>
                ))}
              </div>
              {years.length > 0 && (
                <div aria-hidden="true" className="text-muted-foreground flex pt-0.5 text-xs">
                  {years.map(({ bar, count }, index) => (
                    <span
                      key={bar.year}
                      className={cn(
                        "min-w-0 text-center whitespace-nowrap md:overflow-hidden",
                        index > 0 && "border-s",
                      )}
                      style={{ flex: count }}
                    >
                      <span className="sticky inset-x-1">{label({ year: bar.year }, "short")}</span>
                    </span>
                  ))}
                </div>
              )}
            </div>
          </div>
        </div>
        <ul
          data-testid="chart-legend"
          className="text-muted-foreground flex flex-wrap justify-center gap-x-5 gap-y-1 text-xs"
        >
          {view === "total" ? (
            <LegendItem style={fill("var(--chart-1)", false)} label={t("income:report.received")} />
          ) : (
            series.map((entry) => (
              <LegendItem
                key={entry.id ?? "other"}
                style={fill(entry.color, false)}
                label={
                  entry.id !== undefined && cashIds.has(entry.id)
                    ? t("income:report.cash")
                    : (entry.label ?? t("income:other"))
                }
              />
            ))
          )}
          {hasEstimate && (
            <LegendItem
              style={fill(view === "total" ? "var(--chart-1)" : "var(--muted-foreground)", true)}
              label={t("income:report.estimated")}
            />
          )}
          {hasPrevious && (
            <LegendItem
              style={fill("var(--chart-stone)", false)}
              label={
                byYear ? t("income:report.year_before") : t("income:report.same_month_year_before")
              }
              isShown={isPreviousShown}
              onToggle={() => setIsPreviousShown(!isPreviousShown)}
            />
          )}
        </ul>
      </CardContent>
    </Card>
  );
}
