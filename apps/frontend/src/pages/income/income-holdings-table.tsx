import { TickerAvatar } from "@/components/ticker-avatar";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import type { IncomeReport, IncomeReportHolding } from "@/lib/types";
import {
  AmountDisplay,
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  useNumberFormatting,
} from "@wealthfolio/ui";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { IncomeInfo } from "./income-info";

/** The holdings the table starts with. */
const FIRST_HOLDINGS = 10;

export function IncomeHoldingsTable({ report }: { report: IncomeReport }) {
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  const { formatPercent, formatDecimal } = useNumberFormatting();
  const [showsAll, setShowsAll] = useState(false);
  const { holdings, currency } = report;
  const visible = showsAll ? holdings : holdings.slice(0, FIRST_HOLDINGS);
  const paidCount = holdings.filter((holding) => holding.received !== 0).length;
  const largestShare = Math.max(0, ...holdings.map((holding) => holding.share ?? 0));

  const amount = (value: number | null, isEstimate = false) =>
    value === null ? (
      <span className="text-muted-foreground">—</span>
    ) : (
      <>
        {isEstimate && "≈ "}
        <AmountDisplay value={value} currency={currency} isHidden={isBalanceHidden} />
      </>
    );
  const percent = (value: number | null) =>
    value === null ? (
      <span className="text-muted-foreground">—</span>
    ) : (
      formatPercent(value, { digits: 1 })
    );
  const subtitle = (holding: IncomeReportHolding) =>
    holding.isShortHistory
      ? t("income:report.held_under_a_year")
      : holding.isCash
        ? null
        : holding.name;

  return (
    <Card className="min-w-0">
      <CardHeader className="flex flex-row flex-wrap items-baseline justify-between gap-2 space-y-0 pb-2">
        <CardTitle className="text-sm font-medium">{t("income:report.all_holdings")}</CardTitle>
        <span className="text-muted-foreground text-xs">
          {t("income:report.paid_count", { count: paidCount, number: formatDecimal(paidCount) })}
        </span>
      </CardHeader>
      <CardContent className="flex flex-col gap-2">
        <div className="overflow-x-auto">
          <table className="w-full text-sm whitespace-nowrap tabular-nums">
            <caption className="sr-only">{t("income:report.all_holdings")}</caption>
            <thead className="text-muted-foreground text-xs">
              <tr className="border-b">
                <th scope="col" className="py-2 pe-2 text-start font-normal">
                  {t("income:report.holding")}
                </th>
                <th scope="col" className="px-2 text-end font-normal">
                  {t("income:report.received")}
                </th>
                <th scope="col" className="px-2 text-end font-normal max-sm:hidden">
                  {t("income:report.next_12_months_short")}
                </th>
                <th scope="col" className="ps-2 text-end font-normal sm:px-2">
                  <span className="inline-flex items-center gap-0.5">
                    {t("income:report.yield")}
                    <IncomeInfo label={t("income:report.yield")}>
                      {t("income:report.yield_note")}
                    </IncomeInfo>
                  </span>
                </th>
                <th scope="col" className="px-2 text-end font-normal max-sm:hidden">
                  {t("income:report.on_cost")}
                </th>
                <th scope="col" className="ps-2 text-end font-normal max-sm:hidden">
                  {t("income:report.share")}
                </th>
              </tr>
            </thead>
            <tbody>
              {visible.map((holding) => (
                <tr key={holding.assetId} className="border-b last:border-b-0">
                  <th scope="row" className="py-2 pe-2 text-start font-normal">
                    <div className="flex items-center gap-2.5">
                      <TickerAvatar
                        symbol={holding.symbol}
                        assetId={holding.assetId}
                        className="size-7 shrink-0"
                      />
                      {/* A width, as small screens override max-w. */}
                      <div className="w-28 leading-tight sm:w-52">
                        <p dir="auto" className="truncate font-semibold rtl:text-right">
                          <bdi>{holding.isCash ? t("income:report.cash") : holding.symbol}</bdi>
                        </p>
                        {subtitle(holding) && (
                          <p
                            dir="auto"
                            className="text-muted-foreground truncate text-xs rtl:text-right"
                          >
                            <bdi>{subtitle(holding)}</bdi>
                          </p>
                        )}
                      </div>
                    </div>
                  </th>
                  <td className="px-2 text-end font-medium">{amount(holding.received)}</td>
                  <td className="px-2 text-end max-sm:hidden">{amount(holding.nextYear, true)}</td>
                  <td className="ps-2 text-end sm:px-2">{percent(holding.yieldOnValue)}</td>
                  <td className="px-2 text-end max-sm:hidden">{percent(holding.yieldOnCost)}</td>
                  <td className="ps-2 max-sm:hidden">
                    <div className="flex items-center justify-end gap-2">
                      <span
                        aria-hidden="true"
                        className="bg-muted h-1.5 w-11 overflow-hidden rounded-full"
                      >
                        <span
                          className="block h-full rounded-full bg-(--chart-1)"
                          style={{
                            width: `${largestShare > 0 ? (Math.max(0, holding.share ?? 0) / largestShare) * 100 : 0}%`,
                          }}
                        />
                      </span>
                      <span className="w-12 text-end">{percent(holding.share)}</span>
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
            <tfoot className="border-t font-semibold">
              <tr>
                <th scope="row" className="py-3 pe-2 text-start">
                  {t("income:report.view_total")}
                </th>
                <td className="px-2 text-end">{amount(report.received)}</td>
                <td className="px-2 text-end max-sm:hidden">{amount(report.nextYear, true)}</td>
                <td className="ps-2 text-end sm:px-2">{percent(report.yieldOnValue)}</td>
                <td className="px-2 text-end max-sm:hidden">{percent(report.yieldOnCost)}</td>
                <td className="max-sm:hidden" />
              </tr>
            </tfoot>
          </table>
        </div>
        {holdings.length > FIRST_HOLDINGS && (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="self-center"
            onClick={() => setShowsAll(!showsAll)}
          >
            {showsAll
              ? t("performance:series_table.show_less")
              : t("performance:series_table.show_all", { count: holdings.length })}
          </Button>
        )}
      </CardContent>
    </Card>
  );
}
