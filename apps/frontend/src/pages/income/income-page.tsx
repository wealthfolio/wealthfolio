import { getIncomeReport } from "@/adapters";
import { AccountScopeSelector } from "@/components/account-filter-selector";
import { HoldingsScopeNotice } from "@/components/holdings-scope-notice";
import { DatePeriodPicker } from "@/features/spending/components/date-period-picker";
import { addMonthsToMonthKey } from "@/features/spending/lib/month-period";
import { formatZonedDateKey, localDateParts } from "@/features/spending/lib/timezone";
import { yearLabel } from "@/features/spending/lib/year-period";
import { useAccounts } from "@/hooks/use-accounts";
import { usePersistentState } from "@/hooks/use-persistent-state";
import { useAccountScopeStore } from "@/lib/account-scope-store";
import { isHoldingsScopeReady } from "@/lib/holdings-scope";
import { QueryKeys } from "@/lib/query-keys";
import { useSettingsContext } from "@/lib/settings-provider";
import type { IncomeReport } from "@/lib/types";
import { cn, parseLocalDate } from "@/lib/utils";
import { useQuery } from "@tanstack/react-query";
import { DateRangeSelector, useDateFormatting, useNumberFormatting } from "@wealthfolio/ui";
import { Card, CardContent, CardHeader } from "@wealthfolio/ui/components/ui/card";
import {
  Empty,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from "@wealthfolio/ui/components/ui/empty";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Skeleton } from "@wealthfolio/ui/components/ui/skeleton";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { IncomeBarSheet } from "./income-bar-sheet";
import { incomeBars } from "./income-bars";
import { INCOME_CARD_CLASS, IncomeCards } from "./income-cards";
import { IncomeChart } from "./income-chart";
import { IncomeHoldingsTable } from "./income-holdings-table";
import {
  DEFAULT_INCOME_PERIOD,
  INCOME_HIDDEN_DATE_RANGES,
  incomePeriodForRange,
  incomePeriodView,
  type IncomePeriod,
  type IncomePeriodView,
} from "./income-period";
import { IncomeUpcoming } from "./income-upcoming";
import { UnconvertedCurrenciesNotice } from "./unconverted-currencies-notice";

function IncomePeriodSelector({
  view,
  todayISO,
  onChange,
}: {
  view: IncomePeriodView;
  todayISO: string;
  onChange: (period: IncomePeriod) => void;
}) {
  const { period, range } = view;
  const today = parseLocalDate(todayISO);
  return (
    <DateRangeSelector
      asOf={today}
      value={range}
      onChange={(next) => {
        const picked = incomePeriodForRange(next, todayISO);
        if (picked) onChange(picked);
      }}
      hiddenRanges={INCOME_HIDDEN_DATE_RANGES}
      renderCustomPicker={() => (
        <DatePeriodPicker
          appearance="header"
          customMonth={period.kind === "month" ? period.monthKey : null}
          customYear={period.kind === "year" ? period.year : null}
          customRange={period.kind === "range" ? range : undefined}
          initialCustomRange={period.kind === "preset" && period.code === "ALL" ? undefined : range}
          maxMonth={addMonthsToMonthKey(todayISO.slice(0, 7), -1)}
          maxYear={today.getFullYear() - 1}
          onCustomMonthChange={(monthKey) =>
            onChange(monthKey ? { kind: "month", monthKey } : DEFAULT_INCOME_PERIOD)
          }
          onCustomYearChange={(year) =>
            onChange(year === null ? DEFAULT_INCOME_PERIOD : { kind: "year", year })
          }
          onCustomRangeChange={(next) => {
            const picked = next ? incomePeriodForRange(next, todayISO) : DEFAULT_INCOME_PERIOD;
            if (picked) onChange(picked);
          }}
        />
      )}
    />
  );
}

function IncomeContent({ report, period }: { report: IncomeReport; period: IncomePeriod }) {
  const { t } = useTranslation();
  const formatting = useDateFormatting();
  const { formatDecimal } = useNumberFormatting();
  const { accounts } = useAccounts({ filterActive: false });
  const bars = useMemo(() => {
    const names = new Map(accounts.map((account) => [account.id, account.name]));
    return incomeBars(report.months).map((bar) => ({
      ...bar,
      items: bar.items.map((item) => ({
        ...item,
        accountName: item.accountName || (names.get(item.accountId) ?? ""),
      })),
    }));
  }, [report.months, accounts]);
  const cashIds = useMemo(
    () => new Set(report.holdings.filter(({ isCash }) => isCash).map(({ assetId }) => assetId)),
    [report.holdings],
  );
  const [pickedKey, setPickedKey] = useState<string>();
  const [isDetailOpen, setIsDetailOpen] = useState(false);
  const selected = bars.find((bar) => bar.key === pickedKey);

  const receivedTitle = (() => {
    if (period.kind === "preset") {
      switch (period.code) {
        case "YTD":
          return t("income:report.received_this_year");
        case "ALL":
          return t("income:report.received_all_time");
        case "3Y":
        case "5Y":
          return t("income:report.received_last_years", {
            number: formatDecimal(period.code === "3Y" ? 3 : 5),
          });
        default:
          return t("income:report.received_last_12_months");
      }
    }
    const from = localDateParts(parseLocalDate(report.startDate ?? report.endDate));
    const dates =
      period.kind === "year"
        ? yearLabel(period.year, formatting)
        : period.kind === "month"
          ? formatting.formatCalendarDate(from, {
              calendar: "gregory",
              month: "long",
              year: "numeric",
            })
          : formatting.formatCalendarDateRange(
              from,
              localDateParts(parseLocalDate(report.endDate)),
              { calendar: "gregory", year: "numeric", month: "short", day: "numeric" },
            );
    return t("income:report.received_in", { period: dates });
  })();

  const isComplete = isHoldingsScopeReady(report.incompleteAccounts);
  const notices = (
    <>
      <HoldingsScopeNotice isComplete={isComplete} incompleteAccounts={report.incompleteAccounts} />
      <UnconvertedCurrenciesNotice
        currencies={report.unconvertedCurrencies}
        baseCurrency={report.currency}
      />
    </>
  );

  if (report.holdings.length === 0) {
    return (
      <>
        {notices}
        <Empty className="mx-auto flex max-w-105 items-center justify-center pt-12">
          <EmptyHeader>
            <EmptyMedia variant="icon">
              <Icons.DollarSign className="size-10" />
            </EmptyMedia>
            <EmptyTitle>{t("income:no_income_data")}</EmptyTitle>
            <EmptyDescription>{t("income:no_income_data_desc")}</EmptyDescription>
          </EmptyHeader>
        </Empty>
      </>
    );
  }

  return (
    <>
      {notices}
      <IncomeCards
        report={report}
        bars={bars}
        receivedTitle={receivedTitle}
        comparison={
          period.kind === "preset" && period.code === "1Y"
            ? t("income:report.vs_12_months_before")
            : t("income:report.vs_year_earlier")
        }
      />
      <div
        className={cn(
          "grid gap-4",
          report.upcoming.length > 0 && "xl:grid-cols-[minmax(0,2.2fr)_minmax(0,1fr)]",
        )}
      >
        <IncomeChart
          className="min-w-0"
          bars={bars}
          endDate={report.endDate}
          cashIds={cashIds}
          currency={report.currency}
          selectedKey={isDetailOpen ? selected?.key : undefined}
          onSelect={(key) => {
            setPickedKey(key);
            setIsDetailOpen(true);
          }}
        />
        {report.upcoming.length > 0 && <IncomeUpcoming report={report} />}
      </div>
      <IncomeHoldingsTable report={report} />
      {selected && (
        <IncomeBarSheet
          open={isDetailOpen}
          onOpenChange={setIsDetailOpen}
          bars={bars}
          selected={selected}
          report={report}
          onSelect={setPickedKey}
        />
      )}
    </>
  );
}

export default function IncomePage() {
  const { t } = useTranslation();
  const { settings } = useSettingsContext();
  const todayISO = formatZonedDateKey(new Date(), settings?.timezone);
  const [storedPeriod, setPeriod] = usePersistentState<IncomePeriod>(
    "income:period",
    DEFAULT_INCOME_PERIOD,
  );
  const view = useMemo(() => incomePeriodView(storedPeriod, todayISO), [storedPeriod, todayISO]);
  const { startDate, endDate } = view;

  const accountFilter = useAccountScopeStore((state) => state.scope);
  const setAccountScope = useAccountScopeStore((state) => state.setScope);

  const {
    data: report,
    isLoading,
    error,
  } = useQuery<IncomeReport, Error>({
    // The estimate runs from today, whatever the period.
    queryKey: [QueryKeys.INCOME_REPORT, accountFilter, startDate, endDate, todayISO],
    queryFn: () => getIncomeReport(accountFilter, startDate, endDate),
  });

  const periodSelector = (
    <IncomePeriodSelector view={view} todayISO={todayISO} onChange={setPeriod} />
  );

  return (
    <>
      {/* Keep the selectors mounted as queries change so multi-selection can continue
          through loading, empty, populated and error states. Tablets have no room for
          them beside the tabs. */}
      <div className="pointer-events-auto mb-4 hidden items-center justify-end gap-2 md:flex xl:fixed xl:end-4 xl:top-4 xl:z-20 xl:mb-0">
        <AccountScopeSelector value={accountFilter} onChange={setAccountScope} />
        {periodSelector}
      </div>
      <div className="mb-6 flex items-center justify-end gap-2 md:hidden">
        {periodSelector}
        <AccountScopeSelector value={accountFilter} onChange={setAccountScope} />
      </div>
      <div className="space-y-4 md:space-y-6">
        <h1 className="text-xl font-semibold tracking-tight">{t("income:report.title")}</h1>
        {isLoading ? (
          <IncomeSkeleton />
        ) : error || !report ? (
          <p>
            {t("income:failed_to_load", { error: error?.message || t("income:unknown_error") })}
          </p>
        ) : (
          <IncomeContent report={report} period={view.period} />
        )}
      </div>
    </>
  );
}

function IncomeSkeleton() {
  return (
    <>
      <div className="grid gap-4 md:grid-cols-3">
        {[0, 1, 2].map((index) => (
          <Card key={index} className={INCOME_CARD_CLASS}>
            <Skeleton className="h-3 w-24" />
            <Skeleton className="mt-3 h-7 w-32" />
            <Skeleton className="mt-4 h-2 w-full rounded-full" />
            <Skeleton className="mt-3 h-3 w-3/4" />
          </Card>
        ))}
      </div>
      <Card>
        <CardHeader>
          <Skeleton className="h-4 w-37.5" />
        </CardHeader>
        <CardContent>
          <Skeleton className="h-64 w-full" />
        </CardContent>
      </Card>
    </>
  );
}
