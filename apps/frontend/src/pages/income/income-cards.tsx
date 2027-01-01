import { ExpandablePercent } from "@/components/expandable-percent";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import type { IncomeReport } from "@/lib/types";
import { cn } from "@/lib/utils";
import {
  AmountDisplay,
  badgeVariants,
  Card,
  GainPercent,
  useAmountFormatting,
  useNumberFormatting,
} from "@wealthfolio/ui";
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { incomeSeries, type IncomeBar } from "./income-bars";
import { IncomeInfo } from "./income-info";

/** Payers named under an estimate; the rest share a part. */
const MAX_PAYERS = 4;
/** Holdings named under the yield. */
const HIGHEST_YIELDS = 3;

// The look of the Spending page's summary cards.
export const INCOME_CARD_CLASS =
  "bg-linear-to-br from-white/[0.07] via-transparent to-black/[0.04] p-5 dark:from-white/[0.025] dark:to-black/[0.06]";
const PILL_CLASS = "text-2xs h-auto max-w-full whitespace-normal tabular-nums";

function Stat({
  title,
  info,
  value,
  pill,
  children,
}: {
  title: string;
  /** How the figure is worked out, opened from the title. */
  info?: ReactNode;
  value: ReactNode;
  pill?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <Card className={INCOME_CARD_CLASS}>
      <div className="flex min-h-4 items-center gap-1">
        <h2 className="text-muted-foreground/70 text-2xs font-semibold tracking-[0.12em] uppercase">
          {title}
        </h2>
        {info && <IncomeInfo label={title}>{info}</IncomeInfo>}
      </div>
      <div className="mt-2 flex flex-wrap items-baseline justify-between gap-2">
        <div className="text-lg font-semibold tracking-tight tabular-nums md:text-xl">{value}</div>
        {pill}
      </div>
      <div className="text-2xs mt-4">{children}</div>
    </Card>
  );
}

interface Share {
  key: string;
  label: string;
  value: number;
  color: string;
}

/** A bar split by `shares`, with what each part is below it. */
function ShareBar({ shares }: { shares: Share[] }) {
  const { formatPercent } = useNumberFormatting();
  const total = shares.reduce((sum, { value }) => sum + value, 0);
  return (
    <>
      <div aria-hidden="true" className="flex h-2 gap-px overflow-hidden rounded-full">
        {shares.map(({ key, value, color }) => (
          <span key={key} style={{ flex: value, backgroundColor: color }} />
        ))}
      </div>
      <ul className="mt-3 flex flex-wrap gap-x-3 gap-y-1">
        {shares.map(({ key, label, value, color }) => (
          <li key={key} className="inline-flex items-center gap-1.5">
            <span
              aria-hidden="true"
              className="size-1.5 rounded-full"
              style={{ backgroundColor: color }}
            />
            <span className="text-foreground/80">{label}</span>
            <span className="text-muted-foreground/70 tabular-nums">
              {formatPercent(value / total, { digits: 0 })}
            </span>
          </li>
        ))}
      </ul>
    </>
  );
}

export function IncomeCards({
  report,
  bars,
  receivedTitle,
  comparison,
}: {
  report: IncomeReport;
  bars: IncomeBar[];
  receivedTitle: string;
  comparison: string;
}) {
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  const { formatRoundedAmount } = useAmountFormatting();
  const { formatDecimal, formatPercent } = useNumberFormatting();
  const { currency, growth, nextYear, shortHistoryCount, yieldOnValue, yieldOnCost } = report;
  // An estimate to the cent would look like a promise.
  const rounded = (value: number) =>
    isBalanceHidden ? "••••" : formatRoundedAmount(value, currency);

  const kinds: Share[] = [
    {
      key: "dividends",
      label: t("income:dividends"),
      value: report.dividends,
      color: "var(--chart-1)",
    },
    {
      key: "interest",
      label: t("income:interest"),
      value: report.interest,
      color: "var(--chart-2)",
    },
    {
      key: "other",
      label: t("income:report.other_income"),
      value: report.otherIncome,
      color: "var(--chart-stone)",
    },
  ].filter(({ value }) => value > 0);

  // In the chart's colours.
  const colors = new Map(incomeSeries(bars, "holding").map(({ id, color }) => [id, color]));
  const cashIds = new Set(
    report.holdings.filter(({ isCash }) => isCash).map(({ assetId }) => assetId),
  );
  /** The largest payers of an estimate, then the others together. */
  const payers = (parts: { assetId: string; symbol: string; value: number }[]): Share[] => {
    const shares = parts
      .filter(({ value }) => value > 0)
      .sort((a, b) => b.value - a.value)
      .map(({ assetId, symbol, value }) => ({
        key: assetId,
        label: cashIds.has(assetId) ? t("income:report.cash") : symbol,
        value,
        color: colors.get(assetId) ?? "",
      }));
    const total = shares.reduce((sum, { value }) => sum + value, 0);
    const rest = shares.splice(MAX_PAYERS);
    const others = rest.reduce((sum, { value }) => sum + value, 0);
    // A part that would read 0% says nothing.
    if (others > total * 0.005) {
      shares.push(
        rest.length === 1
          ? rest[0]
          : { key: "", label: t("income:other"), value: others, color: "" },
      );
    }
    // Payers the chart doesn't name take colours it doesn't use.
    const unused = [6, 7, 8, 9].map((index) => `var(--chart-${index})`);
    for (const share of shares) {
      share.color ||= (share.key && unused.shift()) || "var(--chart-stone)";
    }
    return shares;
  };
  const nextYearPayers = payers(
    report.holdings.map((holding) => ({ ...holding, value: holding.nextYear ?? 0 })),
  );
  const percent = (value: number) => formatPercent(value, { digits: 1 });
  const highestYields = report.holdings
    .flatMap(({ assetId, symbol, yieldOnValue: value }) =>
      value ? [{ assetId, symbol, value }] : [],
    )
    .sort((a, b) => b.value - a.value)
    .slice(0, HIGHEST_YIELDS);

  const noEstimate = <p className="text-muted-foreground">{t("income:report.no_estimate")}</p>;

  return (
    <div className="grid gap-4 md:grid-cols-3">
      <Stat
        title={receivedTitle}
        value={
          <AmountDisplay value={report.received} currency={currency} isHidden={isBalanceHidden} />
        }
        pill={
          growth !== null && (
            <span
              className={cn(
                badgeVariants({
                  variant:
                    growth > 0 ? "success-subtle" : growth < 0 ? "destructive-subtle" : "secondary",
                }),
                PILL_CLASS,
              )}
            >
              <ExpandablePercent value={growth} signDisplay="exceptZero">
                <GainPercent value={growth} className="text-2xs" />
              </ExpandablePercent>{" "}
              {comparison}
            </span>
          )
        }
      >
        {kinds.length > 0 && <ShareBar shares={kinds} />}
      </Stat>
      <Stat
        title={t("income:report.next_12_months")}
        info={
          <>
            {t("income:report.estimate_note")}
            {shortHistoryCount > 0 && (
              <>
                {" "}
                {t("income:report.short_history", {
                  count: shortHistoryCount,
                  number: formatDecimal(shortHistoryCount),
                })}
              </>
            )}
          </>
        }
        value={nextYear === null ? "—" : `≈ ${rounded(nextYear)}`}
        pill={
          nextYear !== null && (
            <span className={cn(badgeVariants({ variant: "secondary" }), PILL_CLASS)}>
              {t("income:report.about_a_month", { amount: rounded(nextYear / 12) })}
            </span>
          )
        }
      >
        {nextYearPayers.length > 0 ? <ShareBar shares={nextYearPayers} /> : noEstimate}
      </Stat>
      <Stat
        title={t("income:report.portfolio_yield")}
        info={t("income:report.yield_note")}
        value={yieldOnValue === null ? "—" : percent(yieldOnValue)}
        pill={
          yieldOnCost !== null && (
            <span className={cn(badgeVariants({ variant: "secondary" }), PILL_CLASS)}>
              {t("income:report.on_cost")} {percent(yieldOnCost)}
            </span>
          )
        }
      >
        {highestYields.length > 0 ? (
          <>
            <p className="text-muted-foreground/70">{t("income:report.highest_yields")}</p>
            <ul className="mt-1.5 flex flex-wrap gap-x-3 gap-y-1">
              {highestYields.map(({ assetId, symbol, value }) => (
                <li key={assetId} className="inline-flex items-center gap-1.5">
                  <bdi className="text-foreground/80">{symbol}</bdi>
                  <span className="text-muted-foreground/70 tabular-nums">{percent(value)}</span>
                </li>
              ))}
            </ul>
          </>
        ) : (
          noEstimate
        )}
      </Stat>
    </div>
  );
}
