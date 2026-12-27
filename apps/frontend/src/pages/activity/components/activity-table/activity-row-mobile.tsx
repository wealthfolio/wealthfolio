import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useLocation, useNavigate } from "react-router-dom";

import { NeedsReviewMark } from "@/components/needs-review";
import { PhoneListRow } from "@/components/phone-list";
import { SelectionCheckbox } from "@/components/selection-checkbox";
import { TickerAvatar } from "@/components/ticker-avatar";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { activityValueSign, localizeActivityRowLabel } from "@/lib/activity-utils";
import type { ActivityDetails } from "@/lib/types";
import { cn } from "@/lib/utils";
import { AmountDisplay, useAmountFormatting } from "@wealthfolio/ui";

import { ActivityOperations } from "../activity-operations";

interface ActivityRowMobileProps {
  activity: ActivityDetails;
  isFirst: boolean;
  isLast: boolean;
  title: string;
  avatarSymbol: string;
  /** Shown only in a list without day headings. */
  date: string | null;
  /** The contract of an option trade. */
  option: string | null;
  quantity: string | null;
  /** The price of a unit, when the list shows prices. */
  unitPrice: number | null;
  /** Named when the list covers several accounts. */
  accountName: string | null;
  /** Null for an activity without a value of its own, such as a split. */
  value: number | null;
  cashBalance?: { balance: number; currency: string };
  /** The page of the holding the activity is about. */
  holdingPath: string | null;
  accountType?: string;
  /** Set while rows are being selected: a tap then picks the row. */
  selection?: { isSelected: boolean; onToggle: () => void };
  onStartSelecting?: () => void;
  onEdit: (activity: ActivityDetails) => void;
  onDelete: (activity: ActivityDetails) => void;
  onDuplicate: (activity: ActivityDetails) => Promise<void>;
  onLinkTransfer?: (activity: ActivityDetails) => void;
  onUnlinkTransfer?: (activity: ActivityDetails) => void;
}

/** One investment activity in the compact phone list, laid out as Spending's rows are. */
export function ActivityRowMobile({
  activity,
  isFirst,
  isLast,
  title,
  avatarSymbol,
  date,
  option,
  quantity,
  unitPrice,
  accountName,
  value,
  cashBalance,
  holdingPath,
  accountType,
  selection,
  onStartSelecting,
  onEdit,
  onDelete,
  onDuplicate,
  onLinkTransfer,
  onUnlinkTransfer,
}: ActivityRowMobileProps) {
  const { t } = useTranslation();
  const { formatPrice } = useAmountFormatting();
  const navigate = useNavigate();
  const { pathname } = useLocation();
  const { isBalanceHidden } = useBalancePrivacy();
  const [menuOpen, setMenuOpen] = useState(false);
  const sign = activityValueSign(activity.activityType, accountType);
  const price =
    unitPrice === null
      ? null
      : isBalanceHidden
        ? "••••"
        : formatPrice(unitPrice, activity.currency);
  const details = [
    date,
    localizeActivityRowLabel(t, activity),
    option,
    quantity && price ? `${quantity} @ ${price}` : quantity,
    // Last, so a line too long for the screen cuts into the name alone.
    accountName,
  ].filter(Boolean);

  return (
    <PhoneListRow
      isFirst={isFirst}
      isLast={isLast}
      needsReview={activity.needsReview}
      isSelected={selection?.isSelected}
      isMenuOpen={menuOpen}
      onTap={() => (selection ? selection.onToggle() : onEdit(activity))}
      onHold={selection ? undefined : () => setMenuOpen(true)}
    >
      {selection && (
        <SelectionCheckbox
          checked={selection.isSelected}
          onCheckedChange={selection.onToggle}
          aria-label={
            selection.isSelected
              ? t("spending:transactions.deselect")
              : t("spending:transactions.select")
          }
          className="shrink-0"
        />
      )}
      <TickerAvatar
        symbol={avatarSymbol}
        exchangeMic={activity.exchangeMic}
        instrumentType={activity.instrumentType}
        assetId={activity.assetId}
        // Without a logo, four letters do not fit this size.
        fallbackLabel={title.slice(0, 3)}
        className="size-7 shrink-0"
        labelClassName="text-2xs"
      />
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          {activity.needsReview && <NeedsReviewMark label={t("activity:detail.needs_review")} />}
          <span
            dir="auto"
            className="text-foreground min-w-0 flex-1 truncate text-sm font-medium rtl:text-right"
          >
            {title}
          </span>
          {value !== null && (
            <span
              className={cn(
                "shrink-0 text-sm font-medium tabular-nums",
                sign === "+" ? "text-success" : "text-foreground",
              )}
            >
              {/* In a right-to-left page the sign stays in front of its amount. */}
              <bdi>
                {value > 0 && sign}
                <AmountDisplay
                  value={value}
                  currency={activity.currency}
                  isHidden={isBalanceHidden}
                />
              </bdi>
            </span>
          )}
        </div>
        <div className="text-muted-foreground mt-0.5 flex items-center gap-1.5 text-xs">
          <span className="min-w-0 truncate">{details.join(" · ")}</span>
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
      {!selection && (
        <ActivityOperations
          activity={activity}
          onSelect={onStartSelecting}
          onEdit={onEdit}
          onDelete={onDelete}
          onDuplicate={onDuplicate}
          onLinkTransfer={onLinkTransfer}
          onUnlinkTransfer={onUnlinkTransfer}
          accountType={accountType}
          touch
          menu={{ open: menuOpen, onOpenChange: setMenuOpen }}
          onViewHolding={
            holdingPath && holdingPath !== pathname ? () => navigate(holdingPath) : undefined
          }
        />
      )}
    </PhoneListRow>
  );
}
