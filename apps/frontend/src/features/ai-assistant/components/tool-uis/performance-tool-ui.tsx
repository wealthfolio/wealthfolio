import { ExpandablePercent } from "@/components/expandable-percent";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { Alert, AlertDescription, AlertTitle } from "@wealthfolio/ui/components/ui/alert";
import { useSettingsContext } from "@/lib/settings-provider";
import { cn } from "@/lib/utils";
import type { ToolCallMessagePartProps } from "@assistant-ui/react";
import { makeAssistantToolUI } from "@assistant-ui/react";
import {
  Badge,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  Skeleton,
  useAmountFormatting,
  useDateFormatting,
} from "@wealthfolio/ui";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { memo, useMemo, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import {
  normalizePerformanceToolResult,
  performanceToolPeriodPnl,
  type PerformanceToolResult as PerformanceResult,
} from "./performance-tool-semantics";
import { returnViewShortName } from "@/components/return-percent";
import { useReturnMethod } from "@/hooks/use-return-method";
import { presentReturnViews, type ChosenReturnView } from "@/lib/performance";
import { CompactToolCard } from "./shared";

// ============================================================================
// Types
// ============================================================================

interface GetPerformanceArgs {
  accountId?: string;
  startDate?: string;
  endDate?: string;
  displayMode?: "compact" | "full";
}

/** The chosen return method, or the labelled stand-in the rest of the app shows. */
function chosenToolReturn(result: PerformanceResult, chosen: ChosenReturnView) {
  return presentReturnViews(
    {
      value: (view) => result.returns[view].period,
      annualized: (view) => result.returns[view].annualized,
      reason: (view) => result.returns[view].unavailableReason,
    },
    chosen,
  );
}

// ============================================================================
// Components
// ============================================================================

function PerformanceLoadingSkeleton() {
  return (
    <Card className="bg-muted/40 border-primary/10">
      <CardHeader className="pb-3">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2">
            <Skeleton className="h-5 w-24" />
            <Skeleton className="h-5 w-16" />
          </div>
          <Skeleton className="h-4 w-32" />
        </div>
      </CardHeader>
      <CardContent className="max-h-80 space-y-4">
        {/* Main return display skeleton */}
        <div className="flex items-baseline gap-3">
          <Skeleton className="h-10 w-28" />
          <Skeleton className="h-6 w-24" />
        </div>
        {/* Metrics grid skeleton */}
        <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
          {Array.from({ length: 4 }).map((_, index) => (
            <div key={index} className="bg-background/60 flex flex-col gap-1 rounded-lg border p-3">
              <Skeleton className="h-3 w-16" />
              <Skeleton className="h-5 w-20" />
            </div>
          ))}
        </div>
      </CardContent>
    </Card>
  );
}

// Empty state - don't render anything, let LLM explain
function EmptyState() {
  return null;
}

function ErrorState({ message }: { message?: string }) {
  const { t } = useTranslation();
  return (
    <Alert variant="destructive">
      <Icons.AlertCircle />
      <AlertTitle>{t("ai:performance.error")}</AlertTitle>
      {message && <AlertDescription className="text-xs">{message}</AlertDescription>}
    </Alert>
  );
}

interface MetricCardProps {
  label: string;
  value: ReactNode;
  subValue?: ReactNode;
  isPositive?: boolean | null;
  isPrivate?: boolean;
}

function MetricCard({ label, value, subValue, isPositive, isPrivate }: MetricCardProps) {
  const colorClass =
    isPositive === true ? "text-gain" : isPositive === false ? "text-loss" : "text-foreground";

  return (
    <div className="bg-background/60 flex flex-col gap-1 rounded-lg border p-3">
      <span className="text-muted-foreground text-xs">{label}</span>
      <span className={cn("text-sm font-semibold tabular-nums", isPrivate ? "" : colorClass)}>
        {value}
      </span>
      {subValue && <span className="text-muted-foreground text-xs tabular-nums">{subValue}</span>}
    </div>
  );
}

// ============================================================================
// Main Component
// ============================================================================

type PerformanceToolUIContentProps = ToolCallMessagePartProps<
  GetPerformanceArgs,
  PerformanceResult
>;

/** Unmemoized content exported for focused component tests. */
export function PerformanceToolUIContentImpl({
  args,
  result,
  status,
}: PerformanceToolUIContentProps) {
  const amountFormatting = useAmountFormatting();
  const dateFormatting = useDateFormatting();

  const { t } = useTranslation();
  const { settings } = useSettingsContext();
  const { returnView } = useReturnMethod();
  const baseCurrency = settings?.baseCurrency ?? "USD";
  const { isBalanceHidden } = useBalancePrivacy();
  const dated = Boolean((args as GetPerformanceArgs | undefined)?.startDate);
  const parsed = useMemo(
    () => normalizePerformanceToolResult(result, baseCurrency, dated),
    [baseCurrency, dated, result],
  );

  const isLoading = status?.type === "running";
  const isIncomplete = status?.type === "incomplete";

  // Format values
  const { formatCurrency } = useMemo(() => {
    const currency = parsed?.currency ?? baseCurrency;
    return {
      formatCurrency: (value: number) =>
        isBalanceHidden
          ? "\u2022\u2022\u2022\u2022\u2022"
          : amountFormatting.formatRoundedAmount(value, currency),
    };
  }, [parsed?.currency, isBalanceHidden, baseCurrency, amountFormatting]);

  // Format date range
  const periodLabel = useMemo(() => {
    if (!parsed?.periodStartDate && !parsed?.periodEndDate) return null;
    const start = parsed.periodStartDate
      ? dateFormatting.formatCalendarDate(parsed.periodStartDate.slice(0, 10), {
          month: "short",
          day: "numeric",
          year: "numeric",
        })
      : t("ai:performance.start");
    const end = parsed.periodEndDate
      ? dateFormatting.formatCalendarDate(parsed.periodEndDate.slice(0, 10), {
          month: "short",
          day: "numeric",
          year: "numeric",
        })
      : t("ai:performance.today");
    return `${start} - ${end}`;
  }, [parsed?.periodStartDate, parsed?.periodEndDate, dateFormatting, t]);

  // Compact mode — just show a one-liner when used as a prerequisite
  if (args?.displayMode === "compact" && parsed && !isLoading) {
    return <CompactToolCard label={t("ai:performance.fetched")} />;
  }

  // Show loading skeleton while running
  if (isLoading) {
    return <PerformanceLoadingSkeleton />;
  }

  // Show error state for incomplete/failed status
  if (isIncomplete) {
    return <ErrorState message={t("ai:performance.interrupted")} />;
  }

  // Show empty state if no valid data
  if (!parsed) {
    return <EmptyState />;
  }

  const typedArgs = args as GetPerformanceArgs | undefined;
  const accountLabel = parsed.id ?? typedArgs?.accountId ?? "Portfolio";
  // Hide UUID-like IDs (e.g., "29628C36-3333-46A2-A1FB-B4D8514D0A74")
  const isUuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(
    accountLabel,
  );
  const presented = chosenToolReturn(parsed, returnView);
  const summaryReturnValue = presented?.value ?? null;
  const periodPnlAmount = performanceToolPeriodPnl(parsed);
  const annualizedReturn = presented?.annualized ?? null;
  const annualizedLabel =
    presented?.view === "twr"
      ? t("performance:metric.annualized_twr")
      : presented?.view === "moneyWeighted"
        ? t("performance:metric.annualized_mwr")
        : t("ai:performance.annualizedReturn");
  // The other method, side by side with the chosen one.
  const otherView: ChosenReturnView = returnView === "twr" ? "moneyWeighted" : "twr";
  const otherReturn = parsed.returns[otherView].period;
  const otherAnnualized = parsed.returns[otherView].annualized;
  // The figure opens its full digits, so the text around it is split off.
  const [annualizedBefore, annualizedAfter] = t("ai:performance.irrAnn", { value: "\0" }).split(
    "\0",
  );
  const isPositiveReturn = summaryReturnValue == null ? null : summaryReturnValue >= 0;
  const TrendIcon = isPositiveReturn ? Icons.TrendingUp : Icons.TrendingDown;

  return (
    <Card className="bg-muted/40 border-primary/10">
      <CardHeader className="pb-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <CardTitle className="text-base">{t("ai:performance.title")}</CardTitle>
            {accountLabel !== "Portfolio" && !isUuid && (
              <Badge variant="outline" className="text-xs uppercase">
                {accountLabel}
              </Badge>
            )}
          </div>
          {periodLabel && (
            <div className="text-muted-foreground flex items-center gap-1.5 text-xs">
              <Icons.CalendarIcon className="size-3.5" />
              <span>{periodLabel}</span>
            </div>
          )}
        </div>
      </CardHeader>
      <CardContent className="max-h-80 space-y-4 overflow-y-auto">
        {/* Primary Return Display */}
        <div className="flex flex-wrap items-baseline gap-3">
          <div className="flex items-center gap-2">
            {summaryReturnValue != null && (
              <TrendIcon className={cn("size-6", isPositiveReturn ? "text-gain" : "text-loss")} />
            )}
            <span
              className={cn(
                "text-3xl font-bold tabular-nums",
                summaryReturnValue == null
                  ? "text-muted-foreground"
                  : isPositiveReturn
                    ? "text-gain"
                    : "text-loss",
              )}
            >
              {summaryReturnValue == null ? (
                t("ai:performance.notAvailableUpper")
              ) : (
                <ExpandablePercent value={summaryReturnValue} signDisplay="exceptZero" />
              )}
            </span>
            {presented && (
              <span className="text-muted-foreground text-xs">
                {returnViewShortName(presented.view, t)}
              </span>
            )}
          </div>
          {periodPnlAmount != null && (
            <span
              className={cn(
                "text-lg font-medium tabular-nums",
                isBalanceHidden
                  ? "text-muted-foreground"
                  : isPositiveReturn
                    ? "text-gain"
                    : "text-loss",
              )}
            >
              {formatCurrency(periodPnlAmount)}
            </span>
          )}
        </div>

        {/* Metrics Grid */}
        <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
          <MetricCard
            label={annualizedLabel}
            value={
              annualizedReturn == null ? (
                t("ai:performance.notAvailable")
              ) : (
                <ExpandablePercent value={annualizedReturn} signDisplay="exceptZero" />
              )
            }
            isPositive={annualizedReturn == null ? null : annualizedReturn >= 0}
          />
          <MetricCard
            label={returnViewShortName(otherView, t)}
            value={
              otherReturn == null ? (
                t("ai:performance.notAvailable")
              ) : (
                <ExpandablePercent value={otherReturn} signDisplay="exceptZero" />
              )
            }
            subValue={
              otherAnnualized == null ? undefined : (
                <>
                  {annualizedBefore}
                  <ExpandablePercent value={otherAnnualized} signDisplay="exceptZero" />
                  {annualizedAfter}
                </>
              )
            }
            isPositive={otherReturn == null ? null : otherReturn >= 0}
          />
          <MetricCard
            label={t("ai:performance.volatility")}
            value={
              parsed.volatility == null ? (
                t("ai:performance.notAvailable")
              ) : (
                <ExpandablePercent value={parsed.volatility} />
              )
            }
            isPositive={null}
          />
          <MetricCard
            label={t("ai:performance.maxDrawdown")}
            value={
              parsed.maxDrawdown == null ? (
                t("ai:performance.notAvailable")
              ) : (
                <ExpandablePercent value={parsed.maxDrawdown} />
              )
            }
            isPositive={parsed.maxDrawdown == null ? null : false}
          />
        </div>

        {/* Currency Badge */}
        {parsed.currency && (
          <div className="flex flex-wrap items-center justify-between gap-2">
            {!!parsed.notApplicableReasons?.length && (
              <span className="text-muted-foreground text-xs">
                {parsed.notApplicableReasons[0]}
              </span>
            )}
            <Badge variant="secondary" className="text-xs uppercase">
              {parsed.currency}
            </Badge>
          </div>
        )}
      </CardContent>
    </Card>
  );
}

// ============================================================================
// Export
// ============================================================================

const PerformanceToolUIContent = memo(PerformanceToolUIContentImpl);

export const PerformanceToolUI = makeAssistantToolUI<GetPerformanceArgs, PerformanceResult>({
  toolName: "get_performance",
  render: (props) => {
    return <PerformanceToolUIContent {...props} />;
  },
});
