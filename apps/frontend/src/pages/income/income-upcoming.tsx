import { TickerAvatar } from "@/components/ticker-avatar";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import type { IncomeReport, IncomeUpcomingPayment } from "@/lib/types";
import { cn } from "@/lib/utils";
import {
  AmountDisplay,
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  Icons,
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
  useDateFormatting,
  useIsMobile,
} from "@wealthfolio/ui";
import { useState } from "react";
import { useTranslation } from "react-i18next";

/** The payments the card shows; the sheet has the others. */
const FIRST_PAYMENTS = 4;

/** Says that a payment is a dividend already announced. */
export function AnnouncedMark() {
  const { t } = useTranslation();
  return (
    <span className="text-success inline-flex items-center gap-1 text-xs whitespace-nowrap">
      <Icons.CheckCircle className="size-3 shrink-0" aria-hidden="true" />
      {t("income:report.announced")}
    </span>
  );
}

function PaymentRow({
  payment,
  currency,
  hasExDate,
}: {
  payment: IncomeUpcomingPayment;
  currency: string;
  hasExDate?: boolean;
}) {
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  const { formatCalendarDate } = useDateFormatting();
  const day = (date: string) => formatCalendarDate(date, { month: "short", day: "numeric" });
  return (
    <li className="flex items-center gap-2.5 py-2">
      <TickerAvatar symbol={payment.symbol} assetId={payment.assetId} className="size-8 shrink-0" />
      <div className="min-w-0 flex-1 leading-tight">
        <p dir="auto" className="truncate text-sm font-semibold rtl:text-right">
          <bdi>{payment.isCash ? t("income:report.cash") : payment.symbol}</bdi>
        </p>
        <p className="text-muted-foreground truncate text-xs">
          {day(payment.date)}
          {hasExDate && payment.exDate && (
            <> · {t("income:report.ex_dividend", { date: day(payment.exDate) })}</>
          )}
        </p>
      </div>
      <div className="flex flex-col items-end leading-tight">
        <span className="text-sm whitespace-nowrap tabular-nums">
          {payment.isEstimate && "≈ "}
          <AmountDisplay value={payment.amount} currency={currency} isHidden={isBalanceHidden} />
        </span>
        {payment.exDate ? (
          <AnnouncedMark />
        ) : (
          <span className="text-muted-foreground text-xs">{t("income:report.estimated")}</span>
        )}
      </div>
    </li>
  );
}

/** Payments by the month they are expected in. */
function PaymentMonths({
  payments,
  currency,
  hasExDates,
}: {
  payments: IncomeUpcomingPayment[];
  currency: string;
  hasExDates?: boolean;
}) {
  const { formatCalendarDate } = useDateFormatting();
  const months = new Map<string, IncomeUpcomingPayment[]>();
  for (const payment of payments) {
    const key = payment.date.slice(0, 7);
    months.set(key, [...(months.get(key) ?? []), payment]);
  }
  return (
    <div className="flex flex-col gap-3">
      {[...months].map(([key, rows]) => {
        const [year, month] = key.split("-").map(Number);
        return (
          <section key={key}>
            <h3 className="text-muted-foreground text-xs">
              {formatCalendarDate(
                { year, month, day: 1 },
                { calendar: "gregory", month: "long", year: "numeric" },
              )}
            </h3>
            <ul>
              {rows.map((payment) => (
                <PaymentRow
                  key={`${payment.date}|${payment.assetId}`}
                  payment={payment}
                  currency={currency}
                  hasExDate={hasExDates}
                />
              ))}
            </ul>
          </section>
        );
      })}
    </div>
  );
}

/** The next payments, with those of the whole year behind them. */
export function IncomeUpcoming({
  report,
  className,
}: {
  report: IncomeReport;
  className?: string;
}) {
  const { t } = useTranslation();
  const isMobile = useIsMobile();
  const [isOpen, setIsOpen] = useState(false);
  const { upcoming, currency } = report;
  return (
    <Card className={cn("flex flex-col", className)}>
      <CardHeader className="flex flex-row items-center justify-between gap-2 space-y-0 pb-3">
        <CardTitle className="text-sm font-medium">{t("income:report.coming_up")}</CardTitle>
        {upcoming.length > FIRST_PAYMENTS && (
          <Button
            type="button"
            variant="link"
            size="sm"
            className="h-auto p-0 text-xs"
            onClick={() => setIsOpen(true)}
          >
            {t("income:report.see_all")}
          </Button>
        )}
      </CardHeader>
      <CardContent>
        <PaymentMonths
          payments={upcoming.slice(0, FIRST_PAYMENTS)}
          currency={currency}
          hasExDates={upcoming.length <= FIRST_PAYMENTS}
        />
      </CardContent>
      <Sheet open={isOpen} onOpenChange={setIsOpen}>
        <SheetContent
          side={isMobile ? "bottom" : "inline-end"}
          className={cn(
            "flex flex-col gap-0 p-0",
            isMobile ? "mx-1 h-[85vh] rounded-t-4xl" : "h-full w-full sm:max-w-md",
          )}
        >
          <SheetHeader className="border-border border-b px-6 py-5 pe-14 text-start">
            <SheetTitle>{t("income:report.coming_up")}</SheetTitle>
            <SheetDescription>{t("income:report.next_12_months")}</SheetDescription>
          </SheetHeader>
          <div className="min-h-0 flex-1 overflow-y-auto px-6 py-5">
            <PaymentMonths payments={upcoming} currency={currency} hasExDates />
            <p className="text-muted-foreground mt-4 text-xs">{t("income:report.estimate_note")}</p>
          </div>
        </SheetContent>
      </Sheet>
    </Card>
  );
}
