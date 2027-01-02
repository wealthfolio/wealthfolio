import { useIsMobileViewport } from "@/hooks/use-platform";
import { cn } from "@/lib/utils";
import {
  activityTexts,
  localizeActivitySubtypeName,
  localizeActivityTypeName,
} from "@/lib/activity-utils";
import { ActivityStatus, ActivityType } from "@/lib/constants";
import { formatOptionExpiration, formatOptionSubtitle, parseOccSymbol } from "@/lib/occ-symbol";
import { getActivityChargeLines } from "@/lib/activity-charges";
import type { ActivityCharge, ActivityDetails } from "@/lib/types";
import {
  Badge,
  Button,
  Icons,
  PriceDisplay,
  QuantityDisplay,
  Separator,
  Sheet,
  SheetContent,
  SheetHeader,
  SheetTitle,
  useAmountFormatting,
  useDateFormatting,
  useNumberFormatting,
} from "@wealthfolio/ui";
import { AmountDisplay } from "@wealthfolio/ui/components/financial/amount-display";
import { useRef } from "react";
import { useTranslation } from "react-i18next";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { RelinkDuplicateResolutionPanel } from "@/features/wealthfolio-connect/components/relink-duplicate-resolution-panel";
import { getProviderMappingReasons } from "./activity-data-grid/types";

/** An activity with no stored amount booked no cash; rendering `Number(null)`
 * would claim it moved exactly zero. */
function StoredAmount({ activity, isHidden }: { activity: ActivityDetails; isHidden: boolean }) {
  if (activity.amount === null || activity.amount.trim() === "") {
    return <span className="text-muted-foreground">—</span>;
  }
  return (
    <AmountDisplay
      value={Number(activity.amount)}
      currency={activity.currency}
      isHidden={isHidden}
    />
  );
}

interface ActivityDetailSheetProps {
  activity: ActivityDetails | null;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

// Status display configuration
const STATUS_CONFIG: Record<
  string,
  { labelKey: string; variant: "default" | "secondary" | "outline" | "destructive" }
> = {
  [ActivityStatus.POSTED]: { labelKey: "activity:detail.status_posted", variant: "default" },
  [ActivityStatus.PENDING]: { labelKey: "activity:detail.status_pending", variant: "secondary" },
  [ActivityStatus.DRAFT]: { labelKey: "activity:detail.status_draft", variant: "outline" },
  [ActivityStatus.VOID]: { labelKey: "activity:detail.status_void", variant: "destructive" },
};

interface DetailRowProps {
  label: string;
  value: React.ReactNode;
  icon?: React.ReactNode;
}

function DetailRow({ label, value, icon }: DetailRowProps) {
  return (
    <div className="flex items-start justify-between gap-4 py-2">
      <div className="text-muted-foreground flex items-center gap-2 text-sm">
        {icon}
        <span>{label}</span>
      </div>
      <div className="text-end text-sm font-medium">{value}</div>
    </div>
  );
}

/** A fee or tax total's lines, labelled as the statement listed them. */
function ChargeLineRows({
  lines,
  currency,
  isHidden,
}: {
  lines: ActivityCharge[];
  currency: string;
  isHidden: boolean;
}) {
  return lines.map((line, index) => (
    <div
      key={`${line.category}-${index}`}
      className="text-muted-foreground flex items-start justify-between gap-4 ps-4 pb-1 text-xs"
    >
      <span>{line.label}</span>
      <AmountDisplay value={Number(line.amount)} currency={currency} isHidden={isHidden} />
    </div>
  ));
}

interface DetailSectionProps {
  title: string;
  icon?: React.ReactNode;
  children: React.ReactNode;
}

function DetailSection({ title, icon, children }: DetailSectionProps) {
  return (
    <div className="space-y-1">
      <div className="flex items-center gap-2 pb-2">
        {icon}
        <h4 className="text-sm font-semibold">{title}</h4>
      </div>
      <div className="bg-muted/30 rounded-lg border p-3">{children}</div>
    </div>
  );
}

export function ActivityReviewReasons({
  activity,
}: {
  activity: Pick<ActivityDetails, "metadata" | "needsReview">;
}) {
  const { t } = useTranslation();
  const reviewReasons = getProviderMappingReasons(activity);

  if (!activity.needsReview || reviewReasons.length === 0) {
    return null;
  }

  return (
    <DetailSection
      title={t("activity:detail.needs_review")}
      icon={<Icons.AlertCircle className="text-warning h-4 w-4" />}
    >
      <ul className="list-disc space-y-1 ps-5 text-sm">
        {reviewReasons.map((reason) => (
          <li key={reason}>{reason}</li>
        ))}
      </ul>
    </DetailSection>
  );
}

export function ActivityDetailSheet({ activity, open, onOpenChange }: ActivityDetailSheetProps) {
  const { t } = useTranslation();
  const isMobile = useIsMobileViewport();
  // The footer Close button is the first control; focusing it would open a tall sheet
  // scrolled to the bottom.
  const titleRef = useRef<HTMLHeadingElement>(null);
  const numberFormatting = useNumberFormatting();
  const amountFormatting = useAmountFormatting();
  const dateFormatting = useDateFormatting();
  const { isBalanceHidden } = useBalancePrivacy();

  if (!activity) return null;

  const statusConfig = activity.status
    ? STATUS_CONFIG[activity.status] || { labelKey: "", variant: "default" as const }
    : null;
  const statusLabel = statusConfig
    ? statusConfig.labelKey
      ? t(statusConfig.labelKey)
      : (activity.status ?? "")
    : null;

  const subtypeDisplay = activity.subtype ? localizeActivitySubtypeName(t, activity.subtype) : null;
  const chargeLines = getActivityChargeLines(activity);
  const texts = activityTexts(activity.description, activity.comment);

  const formatDate = (date: Date | string | undefined) => {
    if (!date) return "—";
    const d = typeof date === "string" ? new Date(date) : date;
    return dateFormatting.formatDateTime(d);
  };

  const formatShortDate = (date: Date | string | undefined) => {
    if (!date) return "—";
    const d = typeof date === "string" ? new Date(date) : date;
    return dateFormatting.formatDate(d);
  };

  // Parse OCC symbol for option activities
  const isOption = activity.instrumentType === "OPTION";
  const parsedOption = isOption ? parseOccSymbol(activity.assetSymbol ?? "") : null;
  // The strike is in the option's quote currency, which can differ from the activity's.
  const optionCurrency = activity.assetQuoteCcy ?? activity.currency;

  // Format option expiration for display (YYYY-MM-DD → "Mar 29, 2025")
  const optionExpirationDisplay = parsedOption?.expiration
    ? formatOptionExpiration(parsedOption.expiration, dateFormatting)
    : undefined;

  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent
        side={isMobile ? "bottom" : "inline-end"}
        initialFocus={titleRef}
        className={cn(
          "overflow-y-auto",
          isMobile ? "mx-1 rounded-t-4xl [--overlay-max-height:90dvh]" : "w-full sm:max-w-lg",
        )}
      >
        <SheetHeader className="pb-4">
          <SheetTitle ref={titleRef} tabIndex={-1} className="flex items-center gap-3 outline-none">
            <div className="bg-primary/10 flex h-10 w-10 items-center justify-center rounded-full">
              <Icons.Receipt className="text-primary h-5 w-5" />
            </div>
            <div className="flex flex-col items-start">
              <span>{t("activity:activity_details")}</span>
              <span className="text-muted-foreground text-xs font-normal">
                {parsedOption
                  ? parsedOption.underlying
                  : activity.assetSymbol || t("activity:detail.cash_transaction")}
              </span>
            </div>
          </SheetTitle>
        </SheetHeader>

        <div className="space-y-6 pb-6 md:pb-8">
          {/* Header Summary */}
          <div className="from-primary/5 to-primary/10 rounded-xl border bg-gradient-to-br p-4">
            <div className="flex items-start justify-between gap-3">
              <div className="min-w-0">
                <div className="text-muted-foreground mb-1 text-xs tracking-wide uppercase">
                  {localizeActivityTypeName(t, activity.activityType)}
                </div>
                {parsedOption ? (
                  <>
                    <div className="text-xl font-bold">{parsedOption.underlying}</div>
                    <div className="text-muted-foreground text-sm">
                      {formatOptionSubtitle(parsedOption, optionCurrency, {
                        ...amountFormatting,
                        ...dateFormatting,
                      })}
                    </div>
                  </>
                ) : (
                  <>
                    {activity.assetSymbol && (
                      <div className="text-xl font-bold">{activity.assetSymbol}</div>
                    )}
                    {activity.assetName && (
                      <div className="text-muted-foreground text-sm">{activity.assetName}</div>
                    )}
                  </>
                )}
              </div>
              <div className="flex shrink-0 flex-col items-end gap-2">
                {statusConfig && <Badge variant={statusConfig.variant}>{statusLabel}</Badge>}
                {activity.needsReview && (
                  <Badge variant="outline" className="border-warning text-warning">
                    <Icons.AlertCircle className="me-1 h-3 w-3" />
                    {t("activity:detail.needs_review")}
                  </Badge>
                )}
              </div>
            </div>
            <Separator className="my-3" />
            <div className="grid grid-cols-2 gap-4">
              <div>
                <div className="text-muted-foreground text-xs">{t("activity:field_date")}</div>
                <div className="font-medium">{formatShortDate(activity.date)}</div>
              </div>
              <div className="text-end">
                <div className="text-muted-foreground text-xs">{t("activity:field_amount")}</div>
                <div className="text-lg font-bold">
                  <StoredAmount activity={activity} isHidden={isBalanceHidden} />
                </div>
              </div>
            </div>
          </div>

          <RelinkDuplicateResolutionPanel
            activity={activity}
            onResolved={() => onOpenChange(false)}
          />

          <ActivityReviewReasons activity={activity} />

          {/* Transaction Details */}
          <DetailSection
            title={t("activity:detail.transaction")}
            icon={<Icons.ArrowLeftRight className="h-4 w-4" />}
          >
            <DetailRow
              label={t("activity:table_type")}
              value={
                <Badge variant="outline">
                  {localizeActivityTypeName(t, activity.activityType)}
                </Badge>
              }
            />
            {subtypeDisplay && (
              <DetailRow label={t("activity:detail.subtype")} value={subtypeDisplay} />
            )}
            <DetailRow label={t("activity:mobile_date_time")} value={formatDate(activity.date)} />
            <DetailRow label={t("activity:field_account")} value={activity.accountName} />
          </DetailSection>

          {/* Option Contract Details */}
          {parsedOption && (
            <DetailSection
              title={t("activity:detail.option_contract")}
              icon={<Icons.BarChart className="h-4 w-4" />}
            >
              <DetailRow label={t("activity:detail.underlying")} value={parsedOption.underlying} />
              <DetailRow
                label={t("activity:table_type")}
                value={<Badge variant="outline">{parsedOption.optionType}</Badge>}
              />
              <DetailRow
                label={t("activity:detail.strike_price")}
                value={<PriceDisplay value={parsedOption.strikePrice} currency={optionCurrency} />}
              />
              <DetailRow label={t("activity:detail.expiration")} value={optionExpirationDisplay} />
              <DetailRow label={t("activity:detail.occ_symbol")} value={activity.assetSymbol} />
            </DetailSection>
          )}

          {/* Financial Details */}
          <DetailSection
            title={t("activity:detail.financial_details")}
            icon={<Icons.DollarSign className="h-4 w-4" />}
          >
            {Number(activity.quantity) !== 0 && (
              <DetailRow
                label={isOption ? t("activity:detail.contracts") : t("activity:activity_quantity")}
                value={
                  <QuantityDisplay value={Number(activity.quantity)} isHidden={isBalanceHidden} />
                }
              />
            )}
            {Number(activity.unitPrice) !== 0 && (
              <DetailRow
                label={
                  isOption ? t("activity:detail.premium_share") : t("activity:activity_unit_price")
                }
                value={
                  <PriceDisplay
                    value={Number(activity.unitPrice)}
                    currency={activity.currency}
                    isHidden={isBalanceHidden}
                  />
                }
              />
            )}
            <DetailRow
              label={isOption ? t("activity:detail.total_premium") : t("activity:field_amount")}
              value={<StoredAmount activity={activity} isHidden={isBalanceHidden} />}
            />
            {(Number(activity.fee ?? 0) !== 0 || !!chargeLines?.fee.length) && (
              <>
                <DetailRow
                  label={t("activity:field_fee")}
                  value={
                    <AmountDisplay
                      value={Number(activity.fee ?? 0)}
                      currency={activity.currency}
                      isHidden={isBalanceHidden}
                    />
                  }
                />
                {chargeLines && (
                  <ChargeLineRows
                    lines={chargeLines.fee}
                    currency={activity.currency}
                    isHidden={isBalanceHidden}
                  />
                )}
              </>
            )}
            {(Number(activity.tax ?? 0) !== 0 || !!chargeLines?.tax.length) && (
              <>
                <DetailRow
                  label={
                    activity.activityType === ActivityType.DIVIDEND
                      ? t("activity:detail.withholding_tax")
                      : t("activity:type_tax")
                  }
                  value={
                    <AmountDisplay
                      value={Number(activity.tax ?? 0)}
                      currency={activity.currency}
                      isHidden={isBalanceHidden}
                    />
                  }
                />
                {chargeLines && (
                  <ChargeLineRows
                    lines={chargeLines.tax}
                    currency={activity.currency}
                    isHidden={isBalanceHidden}
                  />
                )}
              </>
            )}
            {activity.fxRate && (
              <DetailRow
                label={t("activity:detail.fx_rate")}
                value={numberFormatting.formatDecimal(Number(activity.fxRate), {
                  maximumFractionDigits: 8,
                })}
              />
            )}
            <DetailRow label={t("activity:table_currency")} value={activity.currency} />
            {activity.accountCurrency !== activity.currency && (
              <DetailRow
                label={t("activity:detail.account_currency")}
                value={activity.accountCurrency}
              />
            )}
          </DetailSection>

          {/* The source's text, then the user's note when it differs */}
          {texts.description && (
            <DetailSection
              title={t("activity:detail.description")}
              icon={<Icons.FileText className="h-4 w-4" />}
            >
              <p className="text-sm whitespace-pre-wrap">{texts.description}</p>
            </DetailSection>
          )}
          {texts.note && (
            <DetailSection
              title={t("activity:detail.notes")}
              icon={<Icons.FileText className="h-4 w-4" />}
            >
              <p className="text-sm whitespace-pre-wrap">{texts.note}</p>
            </DetailSection>
          )}

          {/* Metadata */}
          <DetailSection
            title={t("activity:detail.record_info")}
            icon={<Icons.Info className="h-4 w-4" />}
          >
            <DetailRow
              label={t("activity:detail.created")}
              value={formatDate(activity.createdAt)}
            />
            <DetailRow
              label={t("activity:detail.updated")}
              value={formatDate(activity.updatedAt)}
            />
          </DetailSection>
        </div>

        {/* Mobile close button */}
        <div className="bg-background border-t p-4 md:hidden">
          <Button className="w-full" onClick={() => onOpenChange(false)}>
            {t("common:close")}
          </Button>
        </div>
      </SheetContent>
    </Sheet>
  );
}
