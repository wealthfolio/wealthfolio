import { TickerAvatar } from "@/components/ticker-avatar";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import type { IncomeReport } from "@/lib/types";
import { cn } from "@/lib/utils";
import {
  AmountDisplay,
  Button,
  Icons,
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
  useIsMobile,
} from "@wealthfolio/ui";
import { useTranslation } from "react-i18next";
import { itemsByAsset, type IncomeBar } from "./income-bars";
import { AnnouncedMark } from "./income-upcoming";
import { useIncomeBarLabel } from "./use-income-bar-label";

/** What makes up the month or year picked in the chart. */
export function IncomeBarSheet({
  open,
  onOpenChange,
  bars,
  selected,
  report,
  onSelect,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  bars: IncomeBar[];
  selected: IncomeBar;
  report: IncomeReport;
  onSelect: (key: string) => void;
}) {
  const { t } = useTranslation();
  const isMobile = useIsMobile();
  const { isBalanceHidden } = useBalancePrivacy();
  const label = useIncomeBarLabel();
  const index = bars.indexOf(selected);
  const items = itemsByAsset(selected.items).filter((item) => item.received + item.estimated !== 0);
  const holdings = new Map(report.holdings.map((holding) => [holding.assetId, holding]));
  const isEstimate = selected.estimated > 0;
  // Only in a month: a year's total is never announced as a whole.
  const announced = new Set(
    report.upcoming
      .filter(({ exDate, date }) => exDate !== null && date.slice(0, 7) === selected.key)
      .map(({ assetId }) => assetId),
  );
  const amount = (value: number, isEstimated: boolean) => (
    <span className="whitespace-nowrap tabular-nums">
      {isEstimated && "≈ "}
      <AmountDisplay value={value} currency={report.currency} isHidden={isBalanceHidden} />
    </span>
  );
  const step = (offset: -1 | 1, name: string) => (
    <Button
      type="button"
      variant="outline"
      size="icon"
      className="size-8 rounded-full"
      aria-label={name}
      disabled={!bars[index + offset]}
      onClick={() => onSelect(bars[index + offset].key)}
    >
      {offset < 0 ? (
        <Icons.ChevronLeft className="size-4 rtl:rotate-180" />
      ) : (
        <Icons.ChevronRight className="size-4 rtl:rotate-180" />
      )}
    </Button>
  );

  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent
        side={isMobile ? "bottom" : "inline-end"}
        className={cn(
          "flex flex-col gap-0 p-0",
          isMobile ? "mx-1 h-[85vh] rounded-t-4xl" : "h-full w-full sm:max-w-md",
        )}
      >
        <SheetHeader className="border-border border-b px-6 py-5 pe-14 text-start">
          <SheetTitle>{label(selected, "long")}</SheetTitle>
          <SheetDescription>
            {isEstimate && selected.received > 0
              ? t("income:report.partly_estimated")
              : isEstimate
                ? t("income:report.estimated")
                : t("income:report.received")}
          </SheetDescription>
        </SheetHeader>
        <div className="flex items-center justify-between gap-2 px-6 pt-5 pb-3">
          <span className="text-2xl font-semibold" aria-live="polite">
            {amount(selected.received + selected.estimated, isEstimate)}
          </span>
          <div className="flex gap-1.5">
            {step(-1, t("income:report.previous_bar"))}
            {step(1, t("income:report.next_bar"))}
          </div>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto px-6 pb-6">
          {items.length === 0 ? (
            <p className="text-muted-foreground text-sm">{t("income:report.nothing_received")}</p>
          ) : (
            <ul className="divide-y">
              {items.map((item) => {
                const holding = holdings.get(item.assetId);
                return (
                  <li key={item.assetId} className="flex items-center gap-2.5 py-2.5">
                    <TickerAvatar
                      symbol={item.symbol}
                      assetId={item.assetId}
                      className="size-8 shrink-0"
                    />
                    <div className="min-w-0 flex-1 leading-tight">
                      <p dir="auto" className="truncate text-sm font-semibold rtl:text-right">
                        <bdi>{holding?.isCash ? t("income:report.cash") : item.symbol}</bdi>
                      </p>
                      {!holding?.isCash && (
                        <p
                          dir="auto"
                          className="text-muted-foreground truncate text-xs rtl:text-right"
                        >
                          <bdi>{holding?.name}</bdi>
                        </p>
                      )}
                    </div>
                    <div className="flex flex-col items-end text-sm leading-tight">
                      {amount(item.received + item.estimated, item.estimated > 0)}
                      {announced.has(item.assetId) && <AnnouncedMark />}
                    </div>
                  </li>
                );
              })}
            </ul>
          )}
          {isEstimate && (
            <p className="text-muted-foreground mt-4 text-xs">
              {t("income:report.month_estimate_note")}
            </p>
          )}
        </div>
      </SheetContent>
    </Sheet>
  );
}
