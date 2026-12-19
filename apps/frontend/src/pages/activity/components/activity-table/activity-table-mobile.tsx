import { useCallback, useMemo } from "react";

import { TickerAvatar } from "@/components/ticker-avatar";
import {
  calculateActivityValue,
  formatSplitRatio,
  isAssetBackedIncomeActivity,
  isAssetBackedIncomeSubtype,
  isCashActivity,
  isCashTransfer,
  isConversionRow,
  isFeeActivity,
  isIncomeActivity,
  isSecuritiesTransfer,
  isSplitActivity,
  localizeActivityRowLabel,
} from "@/lib/activity-utils";
import { ActivityType } from "@/lib/constants";
import { formatOptionSubtitle, parseOccSymbol } from "@/lib/occ-symbol";
import { useSettingsContext } from "@/lib/settings-provider";
import { ActivityDetails } from "@/lib/types";
import { formatDateTime, cn } from "@/lib/utils";
import {
  AmountDisplay,
  Button,
  Icons,
  PriceDisplay,
  Separator,
  useAmountFormatting,
  useDateFormatting,
  buttonVariants,
  Empty,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
  EmptyDescription,
  EmptyContent,
} from "@wealthfolio/ui";
import { Card } from "@wealthfolio/ui/components/ui/card";
import { Link } from "react-router-dom";
import { connectPagePath } from "@/features/wealthfolio-connect/lib/connect-url";
import { useTranslation } from "react-i18next";
import { useVirtualizer } from "@tanstack/react-virtual";
import { InfiniteScrollTrigger } from "@/components/infinite-scroll-trigger";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import {
  observeCurrentScrollOffset,
  useVirtualScrollContainer,
} from "@/hooks/use-virtual-scroll-container";
import { ActivityOperations } from "../activity-operations";
import { ActivityTypeBadge } from "../activity-type-badge";
import { flattenDayGroups } from "@/lib/day-groups";
import { groupActivitiesByDay } from "./activity-day-groups";
import { ActivityDayHeading } from "./activity-day-header";
import {
  NEEDS_REVIEW_CARD_CLASS,
  NeedsReviewMark,
  NeedsReviewStripe,
} from "@/components/needs-review";

/**
 * Starting heights for virtualized cards. The detailed card grows with the
 * fields an activity carries, so this is only a starting point — each card
 * reports its real height once measured.
 */
const COMPACT_CARD_HEIGHT = 88;
const DETAILED_CARD_HEIGHT = 300;
const DAY_HEADING_HEIGHT = 24;
/** `space-y-2`, moved into the virtualizer's layout maths. */
const CARD_GAP = 8;
/** Cards kept mounted past the viewport edge, so a fast flick stays painted. */
const OVERSCAN = 5;

interface ActivityTableMobileProps {
  activities: ActivityDetails[];
  isLoading?: boolean;
  isCompactView: boolean;
  /**
   * Puts a heading above each day's cards. Only for a list the server returned
   * in date order, where each day is one run of cards.
   */
  groupByDay?: boolean;
  handleEdit: (activity?: ActivityDetails) => void;
  handleDelete: (activity: ActivityDetails) => void;
  onDuplicate: (activity: ActivityDetails) => Promise<void>;
  onLinkTransfer?: (activity: ActivityDetails) => void;
  onUnlinkTransfer?: (activity: ActivityDetails) => void;
  /** Each account's type by id, for the row menu's card actions. */
  accountTypeById?: ReadonlyMap<string, string>;
  filtersActive?: boolean;
  onAdd?: () => void;
  /** Show an "Import from file" button next to the add button when there are no activities. */
  onImport?: () => void;
  /** Show a "Connect Account" button next to the add button when there are no activities. */
  showConnectAccountLink?: boolean;
  onClearFilters?: () => void;
  onLoadMore?: () => void;
  hasNextPage?: boolean;
  isFetching?: boolean;
  isFetchingNextPage?: boolean;
  hasLoadMoreError?: boolean;
}

export const ActivityTableMobile = ({
  activities,
  isLoading = false,
  isCompactView,
  groupByDay = false,
  handleEdit,
  handleDelete,
  onDuplicate,
  onLinkTransfer,
  onUnlinkTransfer,
  accountTypeById,
  filtersActive = false,
  onAdd,
  onImport,
  showConnectAccountLink = false,
  onClearFilters,
  onLoadMore,
  hasNextPage = false,
  isFetching,
  isFetchingNextPage = false,
  hasLoadMoreError = false,
}: ActivityTableMobileProps) => {
  const amountFormatting = useAmountFormatting();
  const dateFormatting = useDateFormatting();
  const { isBalanceHidden } = useBalancePrivacy();
  const { t } = useTranslation();
  const { settings } = useSettingsContext();
  const appTimezone = settings?.timezone?.trim() || undefined;

  // Day headings interleave with the cards, so the virtualizer counts both.
  const listItems = useMemo(() => {
    if (!groupByDay) {
      return activities.map((activity) => ({
        kind: "row" as const,
        key: activity.id,
        item: activity,
      }));
    }
    const groups = groupActivitiesByDay(
      activities,
      (activity) => activity,
      (activity) => formatDateTime(activity.date, dateFormatting, appTimezone).date,
    );
    return flattenDayGroups(groups, (activity) => activity.id);
  }, [activities, appTimezone, dateFormatting, groupByDay]);

  // Embedded lists can share an already-scrolled page rather than their own box.
  const { listRef, scrollElement, scrollMargin } = useVirtualScrollContainer();

  /**
   * Measured heights are cached under this key, and the detailed card is
   * several times the height of the compact one — so the view has to be part
   * of the identity, or a card would be laid out at the height it had under
   * the other view. Changing the key also remounts the row, which is what
   * makes it re-measure: `measureElement` is a stable callback ref, so React
   * never re-runs it for a row that merely re-rendered.
   */
  const getItemKey = useCallback(
    (index: number) =>
      `${isCompactView ? "compact" : "detailed"}:${listItems[index]?.key ?? index}`,
    [listItems, isCompactView],
  );

  const virtualizer = useVirtualizer({
    count: listItems.length,
    getScrollElement: () => scrollElement,
    // Seed the offset before the virtualizer's initial scrollTo. Swipeable views
    // mount neighboring lists while the shared page may already be scrolled.
    observeElementOffset: observeCurrentScrollOffset,
    estimateSize: (index) =>
      listItems[index]?.kind === "header"
        ? DAY_HEADING_HEIGHT
        : isCompactView
          ? COMPACT_CARD_HEIGHT
          : DETAILED_CARD_HEIGHT,
    getItemKey,
    overscan: OVERSCAN,
    scrollMargin,
    // `space-y-2`, which positioned cards no longer inherit.
    gap: CARD_GAP,
  });

  if (isLoading) {
    return (
      <div className="text-muted-foreground flex h-full items-center justify-center text-sm">
        {t("activity:table.loading")}
      </div>
    );
  }

  if (activities.length === 0) {
    return (
      <div className="py-16">
        <Empty>
          <EmptyHeader>
            <EmptyMedia variant="icon">
              <Icons.Activity />
            </EmptyMedia>
            <EmptyTitle>{t("activity:table.no_activities")}</EmptyTitle>
            <EmptyDescription>
              {filtersActive
                ? t("activity:table.no_activities_filtered")
                : t("activity:table.no_activities_desc")}
            </EmptyDescription>
          </EmptyHeader>
          <EmptyContent>
            {filtersActive ? (
              onClearFilters ? (
                <Button variant="outline" onClick={onClearFilters}>
                  {t("activity:table.clear_filters")}
                </Button>
              ) : null
            ) : onAdd ? (
              <div className="flex flex-col items-center gap-3 sm:flex-row">
                <Button onClick={onAdd}>
                  <Icons.Plus className="me-2 h-4 w-4" aria-hidden="true" />
                  {t("activity:add_transaction")}
                </Button>
                {onImport && (
                  <Button variant="outline" onClick={onImport}>
                    <Icons.Import className="me-2 h-4 w-4" aria-hidden="true" />
                    {t("activity:page.import_from_csv")}
                  </Button>
                )}
                {showConnectAccountLink && (
                  <Link
                    to={connectPagePath("activities_empty")}
                    className={buttonVariants({ variant: "outline" })}
                  >
                    <Icons.CloudSync2 className="me-2 h-4 w-4" aria-hidden="true" />
                    {t("activity:page.connect_account")}
                  </Link>
                )}
              </div>
            ) : null}
          </EmptyContent>
        </Empty>
      </div>
    );
  }

  /**
   * One card. Extracted from the list body so the virtualizer can render it
   * inside the positioned wrapper it needs for each row.
   */
  const renderCard = (activity: ActivityDetails) => {
    const symbol = activity.assetSymbol;
    const activityType = activity.activityType;
    const isTransferActivity =
      activityType === ActivityType.TRANSFER_IN || activityType === ActivityType.TRANSFER_OUT;
    const isAssetBackedIncome = isAssetBackedIncomeActivity(activityType, symbol, activity.assetId);
    // A cash dividend names its paying asset too; only the subtype says the
    // income arrived as units with a price.
    const isIncomeInKind = isAssetBackedIncomeSubtype(activityType, activity.subtype);
    const isCash = isTransferActivity
      ? isCashTransfer(activityType, symbol, activity.assetId)
      : isCashActivity(activityType) && !isAssetBackedIncome;
    const hasAsset = Boolean(activity.assetId?.trim());
    const isOptionActivity = activity.instrumentType === "OPTION";
    const parsedOption = isOptionActivity ? parseOccSymbol(symbol) : null;
    const displaySymbol = isCash
      ? t("activity:table.cash")
      : parsedOption
        ? parsedOption.underlying
        : symbol;
    const avatarSymbol = isCash ? "$CASH" : symbol;
    const optionSubtitle = parsedOption
      ? formatOptionSubtitle(parsedOption, activity.assetQuoteCcy ?? activity.currency, {
          ...amountFormatting,
          ...dateFormatting,
        })
      : null;
    const formattedDate = formatDateTime(activity.date, dateFormatting, appTimezone);
    // Under a day heading a card gives only the time; the heading has the date.
    const headedTime = groupByDay
      ? formatDateTime(activity.date, dateFormatting, appTimezone, { omitSeconds: true }).time
      : null;
    const displayValue = calculateActivityValue(activity);
    // The balance after this row; an end-of-day balance goes in its day's
    // heading instead.
    const cashBalance =
      activity.cashBalance != null &&
      activity.cashBalanceCurrency &&
      activity.cashBalanceScope !== "DAY"
        ? { balance: Number(activity.cashBalance), currency: activity.cashBalanceCurrency }
        : undefined;

    // Compact View
    if (isCompactView) {
      const activityTypeLabel = localizeActivityRowLabel(t, activity);
      return (
        <Card
          key={activity.id}
          className={cn(
            "p-3",
            activity.needsReview && ["relative overflow-hidden", NEEDS_REVIEW_CARD_CLASS],
          )}
        >
          {activity.needsReview && <NeedsReviewStripe />}
          <div className="flex items-center gap-3">
            {(() => {
              const inner = (
                <>
                  <TickerAvatar
                    symbol={avatarSymbol}
                    exchangeMic={activity.exchangeMic}
                    instrumentType={activity.instrumentType}
                    assetId={activity.assetId}
                    className="h-10 w-10 flex-shrink-0"
                  />
                  <div className="min-w-0 flex-1">
                    <div className="flex items-baseline justify-between gap-2">
                      <p className="flex min-w-0 items-center gap-1.5 font-semibold">
                        {activity.needsReview && (
                          <NeedsReviewMark label={t("activity:detail.needs_review")} />
                        )}
                        <span className="truncate">{displaySymbol}</span>
                      </p>
                      {activity.activityType !== "SPLIT" && !isConversionRow(activity) && (
                        <AmountDisplay
                          value={displayValue}
                          currency={activity.currency}
                          isHidden={isBalanceHidden}
                          className="shrink-0 text-sm font-semibold"
                        />
                      )}
                    </div>
                    <p className="text-muted-foreground text-xs">
                      {optionSubtitle
                        ? `${activityTypeLabel} · ${optionSubtitle}`
                        : activityTypeLabel}
                    </p>
                    <div className="text-muted-foreground mt-0.5 flex items-center gap-1.5 text-xs">
                      <span>{headedTime ?? formattedDate.date}</span>
                      {!isCash &&
                        !(isIncomeActivity(activity.activityType) && !isAssetBackedIncome) &&
                        !isSplitActivity(activity.activityType) &&
                        !isFeeActivity(activity.activityType) &&
                        activity.quantity && (
                          <>
                            <span>•</span>
                            <span>
                              {isBalanceHidden ? "••••" : activity.quantity}{" "}
                              {isOptionActivity
                                ? t("activity:date_list.contracts")
                                : t("activity:date_list.shares")}
                            </span>
                          </>
                        )}
                      {cashBalance && (
                        <span className="ms-auto flex shrink-0 items-center gap-1">
                          {t("activity:table_balance")}
                          <AmountDisplay
                            value={cashBalance.balance}
                            currency={cashBalance.currency}
                            isHidden={isBalanceHidden}
                          />
                        </span>
                      )}
                    </div>
                  </div>
                </>
              );
              return isCash || !hasAsset ? (
                <div className="flex min-w-0 flex-1 items-center gap-3">{inner}</div>
              ) : (
                <Link
                  to={`/holdings/${encodeURIComponent(activity.assetId)}`}
                  className="flex min-w-0 flex-1 items-center gap-3"
                >
                  {inner}
                </Link>
              );
            })()}
            <ActivityOperations
              activity={activity}
              onEdit={handleEdit}
              onDelete={handleDelete}
              onDuplicate={onDuplicate}
              onLinkTransfer={onLinkTransfer}
              onUnlinkTransfer={onUnlinkTransfer}
              accountType={accountTypeById?.get(activity.accountId)}
              touch
            />
          </div>
        </Card>
      );
    }

    // Detailed View
    return (
      <Card
        key={activity.id}
        className={cn(
          "p-3",
          activity.needsReview && ["relative overflow-hidden", NEEDS_REVIEW_CARD_CLASS],
        )}
      >
        {activity.needsReview && <NeedsReviewStripe />}
        <div className="space-y-2">
          {/* Header: Symbol and Date */}
          <div className="flex items-start justify-between">
            {(() => {
              const inner = (
                <>
                  <TickerAvatar
                    symbol={avatarSymbol}
                    exchangeMic={activity.exchangeMic}
                    instrumentType={activity.instrumentType}
                    assetId={activity.assetId}
                    className="h-10 w-10"
                  />
                  <div>
                    <p className="flex items-center gap-1.5 font-semibold">
                      {activity.needsReview && (
                        <NeedsReviewMark label={t("activity:detail.needs_review")} />
                      )}
                      {displaySymbol}
                    </p>
                    <p className="text-muted-foreground text-xs">
                      {isCash ? activity.currency : (optionSubtitle ?? activity.assetName)}
                    </p>
                  </div>
                </>
              );
              return isCash || !hasAsset ? (
                <div className="flex items-center gap-2">{inner}</div>
              ) : (
                <Link
                  to={`/holdings/${encodeURIComponent(activity.assetId)}`}
                  className="flex items-center gap-2"
                >
                  {inner}
                </Link>
              );
            })()}
            <ActivityOperations
              activity={activity}
              onEdit={handleEdit}
              onDelete={handleDelete}
              onDuplicate={onDuplicate}
              onLinkTransfer={onLinkTransfer}
              onUnlinkTransfer={onUnlinkTransfer}
              accountType={accountTypeById?.get(activity.accountId)}
              touch
            />
          </div>

          <Separator />

          {/* Activity Details Grid */}
          <div className="space-y-1.5 text-sm">
            {/* Date and Type */}
            <div className="flex items-center justify-between">
              <span className="text-muted-foreground">{t("activity:table_date")}</span>
              {headedTime ? (
                <p className="text-end">{headedTime}</p>
              ) : (
                <div className="text-end">
                  <p>{formattedDate.date}</p>
                  <p className="text-muted-foreground text-xs">{formattedDate.time}</p>
                </div>
              )}
            </div>

            <div className="flex items-center justify-between">
              <span className="text-muted-foreground">{t("activity:table_type")}</span>
              <ActivityTypeBadge
                type={activity.activityType}
                subtype={activity.subtype}
                className="text-xs font-normal"
              />
            </div>

            {/* Quantity (if applicable) */}
            {!isCash &&
              !(isIncomeActivity(activity.activityType) && !isAssetBackedIncome) &&
              !isSplitActivity(activity.activityType) &&
              !isFeeActivity(activity.activityType) &&
              activity.quantity && (
                <div className="flex items-center justify-between">
                  <span className="text-muted-foreground">
                    {isOptionActivity ? t("activity:detail.contracts") : t("activity:field_shares")}
                  </span>
                  <span className="font-medium">
                    {isBalanceHidden ? "••••" : activity.quantity}
                  </span>
                </div>
              )}

            {/* Price/Amount */}
            <div className="flex items-center justify-between">
              <span className="text-muted-foreground">
                {activity.activityType === "SPLIT"
                  ? t("activity:table.ratio")
                  : (isCashActivity(activity.activityType) &&
                        !isIncomeInKind &&
                        !isSecuritiesTransfer(activity.activityType, symbol, activity.assetId)) ||
                      isCashTransfer(activity.activityType, symbol, activity.assetId) ||
                      (isIncomeActivity(activity.activityType) && !isIncomeInKind)
                    ? t("activity:form.label_amount")
                    : isOptionActivity
                      ? t("activity:table.premium")
                      : t("activity:field_price")}
              </span>
              <span className="font-medium">
                {activity.activityType === "FEE" || isConversionRow(activity) ? (
                  "-"
                ) : activity.activityType === "SPLIT" ? (
                  formatSplitRatio(Number(activity.amount))
                ) : (isCashActivity(activity.activityType) &&
                    !isIncomeInKind &&
                    !isSecuritiesTransfer(activity.activityType, symbol, activity.assetId)) ||
                  isCashTransfer(activity.activityType, symbol, activity.assetId) ||
                  (isIncomeActivity(activity.activityType) && !isIncomeInKind) ? (
                  <AmountDisplay
                    value={Number(activity.amount)}
                    currency={activity.currency}
                    isHidden={isBalanceHidden}
                  />
                ) : (
                  <PriceDisplay
                    value={Number(activity.unitPrice)}
                    currency={activity.currency}
                    isHidden={isBalanceHidden}
                  />
                )}
              </span>
            </div>

            {/* Fee (if applicable) */}
            {Number(activity.fee) > 0 && activity.activityType !== "SPLIT" && (
              <div className="flex items-center justify-between">
                <span className="text-muted-foreground">{t("activity:table_fee")}</span>
                <AmountDisplay
                  value={Number(activity.fee)}
                  currency={activity.currency}
                  isHidden={isBalanceHidden}
                  className="font-medium"
                />
              </div>
            )}
            {Number(activity.tax) > 0 && activity.activityType !== "SPLIT" && (
              <div className="flex items-center justify-between">
                <span className="text-muted-foreground">{t("activity:table.tax")}</span>
                <AmountDisplay
                  value={Number(activity.tax)}
                  currency={activity.currency}
                  isHidden={isBalanceHidden}
                  className="font-medium"
                />
              </div>
            )}

            {/* Total Value */}
            {activity.activityType !== "SPLIT" && !isConversionRow(activity) && (
              <div className="flex items-center justify-between border-t pt-1.5">
                <span className="text-muted-foreground font-medium">
                  {t("activity:table.total_value")}
                </span>
                <AmountDisplay
                  value={displayValue}
                  currency={activity.currency}
                  isHidden={isBalanceHidden}
                  className="font-semibold"
                />
              </div>
            )}

            {cashBalance && (
              <div className="flex items-center justify-between">
                <span className="text-muted-foreground">{t("activity:table_balance")}</span>
                <AmountDisplay
                  value={cashBalance.balance}
                  currency={cashBalance.currency}
                  isHidden={isBalanceHidden}
                  className="font-medium"
                />
              </div>
            )}

            {/* Account */}
            <div className="flex items-center justify-between">
              <span className="text-muted-foreground">{t("activity:table_account")}</span>
              <div className="text-end">
                <p>{activity.accountName}</p>
                <p className="text-muted-foreground text-xs">{activity.accountCurrency}</p>
              </div>
            </div>
          </div>
        </div>
      </Card>
    );
  };

  return (
    <div
      data-virtual-scroll-parent
      className="min-h-0 flex-1 overflow-auto"
      /* `overflow-anchor: none` keeps the browser from choosing a card in here
         as its scroll anchor: cards are recycled as you scroll, and
         re-anchoring to one that just changed height fights the virtualizer. */
      style={{ overflowAnchor: "none" }}
    >
      <div ref={listRef} className="relative w-full" style={{ height: virtualizer.getTotalSize() }}>
        {virtualizer.getVirtualItems().map((virtualItem) => {
          const listItem = listItems[virtualItem.index];
          if (!listItem) return null;
          return (
            <div
              key={virtualItem.key}
              data-index={virtualItem.index}
              ref={virtualizer.measureElement}
              className="absolute start-0 top-0 w-full"
              style={{ transform: `translateY(${virtualItem.start - scrollMargin}px)` }}
            >
              {listItem.kind === "header" ? (
                <ActivityDayHeading
                  group={listItem.group}
                  date={listItem.group.items[0].date}
                  isPartial={hasNextPage && listItem.isLastGroup}
                />
              ) : (
                renderCard(listItem.item)
              )}
            </div>
          );
        })}
      </div>
      {onLoadMore && (
        <InfiniteScrollTrigger
          onLoadMore={onLoadMore}
          hasNextPage={hasNextPage}
          isFetching={isFetching ?? isFetchingNextPage}
          isFetchingNextPage={isFetchingNextPage}
          hasLoadMoreError={hasLoadMoreError}
        />
      )}
    </div>
  );
};

export default ActivityTableMobile;
