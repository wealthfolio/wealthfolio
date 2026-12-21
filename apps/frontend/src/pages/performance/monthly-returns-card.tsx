import { ExpandablePercent } from "@/components/expandable-percent";
import { returnReasonText, returnViewExplainer, returnViewName } from "@/components/return-percent";
import { yearLabel } from "@/features/spending/lib/year-period";
import { useIntersectionObserver } from "@/hooks/use-intersection-observer";
import { useIsCompactTableViewport } from "@/hooks/use-platform";
import { performanceViewReason, performanceViewSeries } from "@/lib/performance";
import type { TrackedItem } from "@/lib/types";
import { cn } from "@/lib/utils";
import {
  Button,
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
  Icons,
  PercentText,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Skeleton,
  useDateFormatting,
  useNumberFormatting,
} from "@wealthfolio/ui";
import { useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { AccountPicker } from "./comparison-picker";
import { useCalculatePerformanceHistory } from "./hooks/use-performance-data";
import {
  monthlyReturns,
  monthlyReturnScale,
  yearBarScale,
  type CalendarReturn,
  type YearReturns,
} from "./monthly-returns";

/** How much of the gain or loss colour the smallest and largest months get. */
const MIN_SHADE = 8;
const MAX_SHADE = 36;
/** A bar's share of its half of the row, so it never touches the edge. */
const MAX_BAR = 92;
/** The years the table starts with. */
const LATEST_YEARS = 10;
/**
 * How the engine's warnings about what a time-weighted return is built from
 * start (`PartialUnpricedRows`; `NetContributionFlows` and
 * `DegradedFlowProvenance`), and the note for each. They come without a code.
 */
const INPUT_NOTES = [
  { warning: "Some valuation rows", note: "performance:monthly.unpriced_note" },
  { warning: "External cash flow", note: "performance:monthly.estimated_flows_note" },
];

function shade(value: number, scale: number): string | undefined {
  if (value === 0 || scale === 0) return undefined;
  const size = Math.min(Math.abs(value) / scale, 1);
  const percent = Math.round(MIN_SHADE + size * (MAX_SHADE - MIN_SHADE));
  return `color-mix(in srgb, var(${value > 0 ? "--gain" : "--loss"}) ${percent}%, transparent)`;
}

function toneClass(total: CalendarReturn | null): string {
  if (!total || total.value === 0) return "text-muted-foreground";
  return total.value > 0 ? "text-gain" : "text-loss";
}

function isCapped(month: CalendarReturn | null, scale: number): boolean {
  return month != null && Math.abs(month.value) > scale;
}

function useMonthNames(): string[] {
  const { formatCalendarDate } = useDateFormatting();
  return useMemo(
    () =>
      Array.from({ length: 12 }, (_, month) =>
        formatCalendarDate(
          { year: 2024, month: month + 1, day: 1 },
          { calendar: "gregory", month: "short" },
        ),
      ),
    [formatCalendarDate],
  );
}

function ReturnValue({
  value,
  expandable = false,
}: {
  value: CalendarReturn | null;
  /** A tap on a shortened figure opens its digits; off where a tap picks the year. */
  expandable?: boolean;
}) {
  const { t } = useTranslation();
  if (!value) return <span className="text-muted-foreground">–</span>;
  const Percent = expandable ? ExpandablePercent : PercentText;
  return (
    <>
      <Percent value={value.value} digits={1} signDisplay="exceptZero" />
      {value.partial && (
        <>
          <span aria-hidden="true">*</span>
          <span className="sr-only"> {t("performance:monthly.partial")}</span>
        </>
      )}
    </>
  );
}

function MonthBar({ month, scale }: { month: CalendarReturn | null; scale: number }) {
  const isGain = month != null && month.value > 0;
  const size = month && scale > 0 ? Math.min(Math.abs(month.value) / scale, 1) : 0;
  return (
    <div className="relative h-16">
      <div className="bg-border absolute inset-x-0 top-1/2 h-px" />
      {size > 0 && (
        <div
          data-testid="month-bar"
          data-capped={isCapped(month, scale) || undefined}
          className={cn(
            "absolute inset-x-[22%] min-h-px",
            isGain ? "bg-gain bottom-1/2 rounded-t-xs" : "bg-loss top-1/2 rounded-b-xs",
          )}
          style={{ height: `${(size * MAX_BAR) / 2}%` }}
        >
          {isCapped(month, scale) && (
            <div
              className={cn("bg-card absolute inset-x-0 h-0.5", isGain ? "top-1.5" : "bottom-1.5")}
            />
          )}
        </div>
      )}
    </div>
  );
}

interface YearsProps {
  years: YearReturns[];
  /** The monthly return with a cell's full shading. */
  scale: number;
  selected: YearReturns;
  onSelect: (year: number) => void;
}

// One band behind the whole row, drawn by each cell: a row's own background is
// painted cell by cell, with gaps between them, and WebKit doesn't place a row's
// absolute ::after against the row, so it covered the page instead (#3061).
// Each piece reaches 1px into the gaps; the ends are rounded.
const ROW_BAND_CELL =
  "relative before:absolute before:inset-y-0 before:-inset-x-px before:-z-10 first:before:start-0 first:before:rounded-s-md last:before:end-0 last:before:rounded-e-md group-hover:before:bg-muted/50 group-data-[state=selected]:before:bg-muted";

function MonthlyReturnsTable({ years, scale, selected, onSelect }: YearsProps) {
  const { t } = useTranslation();
  const formatting = useDateFormatting();
  const barScale = yearBarScale(selected);
  const monthNames = useMonthNames();
  return (
    <div className="overflow-x-auto">
      <table className="text-2xs isolate w-full border-separate border-spacing-0.5 whitespace-nowrap tabular-nums lg:text-xs">
        <caption className="sr-only">{t("performance:monthly_returns")}</caption>
        <thead className="text-muted-foreground">
          {/* The bars repeat the selected year's row, so only the row is read out. */}
          <tr aria-hidden="true">
            <td className="text-foreground text-center font-medium">
              {yearLabel(selected.year, formatting)}
            </td>
            {selected.months.map((month, index) => (
              <td key={index} className="p-0">
                <MonthBar month={month} scale={barScale} />
              </td>
            ))}
            <td />
          </tr>
          <tr className="h-7">
            <th scope="col" className="font-normal">
              {t("performance:monthly.year")}
            </th>
            {monthNames.map((name) => (
              <th key={name} scope="col" className="w-[7%] font-normal">
                {name}
              </th>
            ))}
            <th scope="col" className="font-normal">
              {t("performance:monthly.total")}
            </th>
          </tr>
        </thead>
        <tbody>
          {years.map(({ year, months, total }) => (
            <tr
              key={year}
              data-state={year === selected.year ? "selected" : undefined}
              className="group h-7 cursor-pointer"
              onClick={() => onSelect(year)}
            >
              <th scope="row" className={cn(ROW_BAND_CELL, "h-7 p-0 font-medium")}>
                <button
                  type="button"
                  aria-pressed={year === selected.year}
                  className={cn(
                    "focus-visible:ring-ring/50 block size-full cursor-pointer rounded-sm px-2 transition-colors outline-none focus-visible:ring-2",
                    year === selected.year
                      ? "text-foreground font-semibold"
                      : "text-muted-foreground group-hover:text-foreground",
                  )}
                >
                  {yearLabel(year, formatting)}
                </button>
              </th>
              {months.map((month, index) => (
                <td
                  key={index}
                  className={cn(ROW_BAND_CELL, "rounded-sm px-1 py-0 text-center")}
                  style={{ backgroundColor: month ? shade(month.value, scale) : undefined }}
                >
                  <ReturnValue value={month} />
                </td>
              ))}
              <td
                className={cn(ROW_BAND_CELL, "px-1 py-0 text-center font-medium", toneClass(total))}
              >
                <ReturnValue value={total} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

/** Twelve columns don't fit below 1024 px: one year at a time, as a grid of months. */
function MonthlyReturnsGrid({ years, scale, selected, onSelect }: YearsProps) {
  const { t } = useTranslation();
  const formatting = useDateFormatting();
  const monthNames = useMonthNames();
  return (
    <div className="flex flex-col gap-3">
      <div
        role="group"
        aria-label={t("performance:monthly.year")}
        // `relative` keeps the years above the tap area of the heading's info button.
        className="relative flex touch-pan-x gap-1 overflow-x-auto overscroll-x-contain"
        data-no-swipe-drag
      >
        {years.map(({ year }) => (
          <Button
            key={year}
            size="sm"
            variant={year === selected.year ? "secondary" : "ghost"}
            aria-pressed={year === selected.year}
            className="shrink-0 tabular-nums"
            onClick={() => onSelect(year)}
          >
            {yearLabel(year, formatting)}
          </Button>
        ))}
      </div>
      <div className="flex items-baseline justify-between gap-2 px-1 text-sm">
        <span>{t("performance:monthly.total")}</span>
        <span className={cn("font-medium tabular-nums", toneClass(selected.total))}>
          <ReturnValue value={selected.total} expandable />
        </span>
      </div>
      <dl className="grid grid-cols-3 gap-1 md:grid-cols-6">
        {selected.months.map((month, index) => (
          <div
            key={index}
            className="rounded-md px-2 py-1.5"
            style={{ backgroundColor: month ? shade(month.value, scale) : undefined }}
          >
            <dt className="text-muted-foreground text-xs">{monthNames[index]}</dt>
            <dd className="text-sm tabular-nums">
              <ReturnValue value={month} expandable />
            </dd>
          </div>
        ))}
      </dl>
    </div>
  );
}

function Message({ children }: { children: ReactNode }) {
  return <div className="text-muted-foreground py-6 text-center text-sm">{children}</div>;
}

function MonthlyReturnsContent({ item, today }: { item: TrackedItem; today: string }) {
  const { t } = useTranslation();
  const { formatDecimal } = useNumberFormatting();
  const isCompact = useIsCompactTableViewport();
  const [chosenYear, setChosenYear] = useState<number | null>(null);
  const [showsAll, setShowsAll] = useState(false);
  const { data, hasErrors, queries } = useCalculatePerformanceHistory({
    selectedItems: [item],
    dateRange: undefined,
  });
  const result = data[0] ?? null;
  // The hook returns a new result on every render; its series stays the same.
  const series = performanceViewSeries(result, "twr");
  const start = result?.amounts?.startDate;
  const years = useMemo(() => monthlyReturns(series, { start, today }), [series, start, today]);
  const scale = useMemo(() => monthlyReturnScale(years), [years]);

  if (hasErrors) {
    return (
      <Message>
        <p>{t("performance:monthly.error")}</p>
        <Button
          size="sm"
          variant="outline"
          className="mt-3"
          onClick={() => queries.forEach((query) => void query.refetch())}
        >
          {t("performance:retry")}
        </Button>
      </Message>
    );
  }
  if (!result) return <Skeleton className="h-40 w-full" />;
  if (years.length === 0) {
    return (
      <Message>
        <p>
          {returnReasonText(result, "twr", t) ??
            performanceViewReason(result, "twr") ??
            t("performance:monthly.unavailable")}
        </p>
        {/* A mixed portfolio always has such an account; after other reasons there may be none. */}
        {result.returns.twr.unavailableReasonCode === "MIXED_TWR_NOT_APPLICABLE" && (
          <p className="text-foreground mt-1">{t("performance:monthly.choose_transactions")}</p>
        )}
      </Message>
    );
  }

  // An older year can be chosen before the screen gets wider: it stays in view.
  const isOlderChosen = years.slice(LATEST_YEARS).some(({ year }) => year === chosenYear);
  const isExpanded = showsAll || isOlderChosen;
  const visibleYears = isCompact || isExpanded ? years : years.slice(0, LATEST_YEARS);
  const selected = visibleYears.find(({ year }) => year === chosenYear) ?? years[0];
  const toggleYears = () => {
    // A year that goes out of view can't stay chosen: its row would be missing.
    if (isOlderChosen) setChosenYear(null);
    setShowsAll(!isExpanded);
  };
  const Layout = isCompact ? MonthlyReturnsGrid : MonthlyReturnsTable;
  const hasPartial = (isCompact ? [selected] : visibleYears).some(
    ({ months, total }) => total?.partial || months.some((month) => month?.partial),
  );
  const barScale = yearBarScale(selected);
  const hasCapped = !isCompact && selected.months.some((month) => isCapped(month, barScale));
  const inputNotes = INPUT_NOTES.filter(({ warning }) =>
    result.dataQuality.warnings?.some((text) => text.startsWith(warning)),
  );
  return (
    <div className="flex flex-col gap-2">
      <Layout years={visibleYears} scale={scale} selected={selected} onSelect={setChosenYear} />
      {!isCompact && years.length > LATEST_YEARS && (
        <Button
          size="sm"
          variant="ghost"
          aria-expanded={isExpanded}
          className="self-center"
          onClick={toggleYears}
        >
          {isExpanded
            ? t("performance:monthly.show_fewer_years")
            : t("performance:monthly.show_all_years", { total: formatDecimal(years.length) })}
        </Button>
      )}
      {(hasPartial || hasCapped) && (
        <div className="text-muted-foreground flex flex-wrap gap-x-4 text-xs" aria-hidden="true">
          {hasPartial && <span>* {t("performance:monthly.partial_note")}</span>}
          {hasCapped && <span>{t("performance:monthly.capped_note")}</span>}
        </div>
      )}
      {inputNotes.map(({ note }) => (
        <p key={note} className="text-muted-foreground text-xs">
          {t(note)}
        </p>
      ))}
    </div>
  );
}

function TimeWeightedInfo() {
  const { t } = useTranslation();
  const name = returnViewName("twr", t);
  return (
    // The name and its button stay on one line.
    <span className="inline-flex items-center gap-1 whitespace-nowrap">
      {name}
      <Popover>
        <PopoverTrigger
          render={
            <Button
              variant="ghost"
              size="icon-xs"
              // Stays 16px on touch so the line keeps its height; the variant's
              // ::after, grown to 44px here, is the tap area.
              className="text-muted-foreground hover:text-foreground size-4 shrink-0 rounded-full p-0 max-lg:size-4 max-lg:after:-inset-[0.9375rem] pointer-coarse:size-4 pointer-coarse:after:-inset-[0.9375rem]"
              aria-label={t("common:component.more_info_about", { label: name })}
            />
          }
        >
          <Icons.Info className="size-3.5" aria-hidden="true" />
        </PopoverTrigger>
        <PopoverContent
          className="w-64 max-w-[calc(100vw-2rem)] text-sm"
          side="bottom"
          align="start"
        >
          {returnViewExplainer("twr", t)}
        </PopoverContent>
      </Popover>
    </span>
  );
}

/** Says what the monthly returns are, in the card's description; a benchmark has none. */
export function MonthlyReturnsNote({ item }: { item: TrackedItem }) {
  const { t } = useTranslation();
  if (item.type === "symbol") return null;
  return (
    <>
      {`${t("performance:monthly.full_history")} · `}
      <TimeWeightedInfo />
    </>
  );
}

/**
 * Every month and year of an account or portfolio, always
 * time-weighted and over its full history, whatever the page's dates and return
 * method. It asks for that history the first time it comes near the visible part
 * of its page, and from then on whenever another item is chosen, but never
 * for a benchmark, whose full history can come from a price provider.
 */
export function MonthlyReturns({
  item,
  today,
}: {
  item: TrackedItem;
  /** The person's current day, as an ISO date. */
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
    content = <Message>{t("performance:monthly.select_account")}</Message>;
  } else if (!isNear) {
    content = <Skeleton className="h-40 w-full" />;
  } else {
    // A new item starts on its own latest year.
    content = <MonthlyReturnsContent key={item.id} item={item} today={today} />;
  }
  return <div ref={nearRef}>{content}</div>;
}

interface MonthlyReturnsCardProps {
  /** The card element's id, so the page can scroll a new card into view. */
  id?: string;
  item: TrackedItem;
  onItemChange: (item: TrackedItem) => void;
  /** The person's current day, as an ISO date. */
  today: string;
  isMobile: boolean;
  /** The card's menu: duplicate, move, remove. */
  actions?: ReactNode;
  /** A saved account may have been deleted: while the accounts load, nothing is asked for. */
  isAccountsPending?: boolean;
}

/** A card of one account's or portfolio's monthly returns, chosen in its title. */
export function MonthlyReturnsCard({
  id,
  item,
  onItemChange,
  today,
  isMobile,
  actions,
  isAccountsPending = false,
}: MonthlyReturnsCardProps) {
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
                description={t("performance:monthly.select_account")}
              />
            </CardTitle>
            {/* Wraps rather than cuts, so the explainer's button stays in reach. */}
            <CardDescription className="mt-0.5 text-xs sm:text-sm">
              {`${t("performance:monthly_returns")} · `}
              <MonthlyReturnsNote item={item} />
            </CardDescription>
          </div>
          {actions && <div className="flex shrink-0 items-center gap-1.5">{actions}</div>}
        </div>
      </CardHeader>
      <CardContent className={cn(isMobile ? "px-3 pb-3" : "px-4 pb-5 sm:px-6")}>
        {isAccountsPending ? (
          <Skeleton className="h-40 w-full" />
        ) : (
          <MonthlyReturns item={item} today={today} />
        )}
      </CardContent>
    </Card>
  );
}
