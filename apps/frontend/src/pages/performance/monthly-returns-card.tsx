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
  Popover,
  PopoverContent,
  PopoverTrigger,
  Skeleton,
  useDateFormatting,
  useNumberFormatting,
} from "@wealthfolio/ui";
import { useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useSearchParams } from "react-router-dom";
import { useCalculatePerformanceHistory } from "./hooks/use-performance-data";
import {
  monthlyReturns,
  monthlyReturnScale,
  yearBarScale,
  type CalendarReturn,
  type YearReturns,
} from "./monthly-returns";
import { performanceItemLabel } from "./performance-view-model";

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

function toneClass(value: number): string {
  if (value === 0) return "text-muted-foreground";
  return value > 0 ? "text-gain" : "text-loss";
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

function ReturnValue({ value }: { value: CalendarReturn | null }) {
  const { formatPercent } = useNumberFormatting();
  const { t } = useTranslation();
  if (!value) return <span className="text-muted-foreground">–</span>;
  return (
    <>
      {formatPercent(value.value, { digits: 1, signDisplay: "exceptZero" })}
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

function MonthlyReturnsTable({ years, scale, selected, onSelect }: YearsProps) {
  const { t } = useTranslation();
  const formatting = useDateFormatting();
  const barScale = yearBarScale(selected);
  const monthNames = useMonthNames();
  return (
    // WebKit's rows fill this box, which would clip the sides of their outline.
    <div className="overflow-x-auto px-px">
      <table className="text-2xs w-full border-separate border-spacing-0.5 whitespace-nowrap tabular-nums lg:text-xs">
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
              // An outline, as a background would show through and change the shades.
              className="hover:outline-border data-[state=selected]:outline-foreground/40 h-7 cursor-pointer rounded-sm outline-1 outline-transparent"
              onClick={() => onSelect(year)}
            >
              <th scope="row" className="h-7 p-0 font-medium">
                <button
                  type="button"
                  aria-pressed={year === selected.year}
                  className={cn(
                    "focus-visible:ring-ring/50 block size-full cursor-pointer rounded-sm px-2 outline-none focus-visible:ring-2",
                    year === selected.year && "bg-muted",
                  )}
                >
                  {yearLabel(year, formatting)}
                </button>
              </th>
              {months.map((month, index) => (
                <td
                  key={index}
                  className="rounded-sm px-1 py-0 text-center"
                  style={{ backgroundColor: month ? shade(month.value, scale) : undefined }}
                >
                  <ReturnValue value={month} />
                </td>
              ))}
              <td className={cn("px-1 py-0 text-center font-medium", toneClass(total.value))}>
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
        <span className={cn("font-medium tabular-nums", toneClass(selected.total.value))}>
          <ReturnValue value={selected.total} />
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
              <ReturnValue value={month} />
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
    ({ months, total }) => total.partial || months.some((month) => month?.partial),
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

/**
 * Every month and year of the selected account or portfolio, always
 * time-weighted and over its full history, whatever the page's dates and return
 * method. It asks for that history the first time it comes near the screen with
 * its tab open, and from then on whenever another item is selected, but never
 * for a benchmark, whose full history can come from a price provider.
 */
export function MonthlyReturnsCard({
  item,
  today,
  isMobile,
}: {
  item: TrackedItem;
  /** The person's current day, as an ISO date. */
  today: string;
  isMobile: boolean;
}) {
  const { t } = useTranslation();
  // A phone renders every Insights tab, and the observer can't tell that this
  // one is off to the side.
  const [searchParams] = useSearchParams();
  const isTabOpen = searchParams.get("tab") === "performance";
  const [isNear, setIsNear] = useState(false);
  const nearRef = useIntersectionObserver(() => setIsNear(true), {
    enabled: isTabOpen && !isNear,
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

  return (
    <Card ref={nearRef} className="flex flex-col">
      <CardHeader className={cn("gap-0.5", isMobile ? "px-3 pt-3 pb-2" : "px-6 pt-5 pb-3")}>
        <CardTitle className={cn("text-lg sm:text-xl", isMobile && "text-base")}>
          {t("performance:monthly_returns")}
        </CardTitle>
        <CardDescription className="text-xs sm:text-sm">
          <bdi>{performanceItemLabel(item, t)}</bdi>
          {item.type !== "symbol" && (
            <>
              {` · ${t("performance:monthly.full_history")} · `}
              <TimeWeightedInfo />
            </>
          )}
        </CardDescription>
      </CardHeader>
      <CardContent className={cn(isMobile ? "px-3 pb-3" : "px-4 pb-5 sm:px-6")}>
        {content}
      </CardContent>
    </Card>
  );
}
