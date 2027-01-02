import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@wealthfolio/ui/components/ui/dropdown-menu";
import { Icons } from "@wealthfolio/ui/components/ui/icons";

import type { Activity, ActivityDetails } from "@/lib/types";
import { ActivityType } from "@/lib/constants";
import { HOVER_SLOT } from "@/lib/hover-slot";
import { cn } from "@/lib/utils";
import { PHONE_ROW_MENU_CLASS } from "@/components/phone-list";
import { ActionPalette, type ActionPaletteGroup } from "@/components/action-palette";
import { Row } from "@tanstack/react-table";
import { Fragment, useState } from "react";
import { useTranslation } from "react-i18next";
import { ActivityDetailSheet } from "./activity-detail-sheet";
import { isRelinkDuplicateActivity } from "@/features/wealthfolio-connect/lib/relink-duplicate";
import { canConvertToTransfer } from "./transfer-link-utils";
import { ActivityLoanPaymentSheet } from "@/pages/asset/alternative-assets/components/activity-loan-payment-sheet";

export interface ActivityOperationsProps<TData> {
  row?: Row<TData>;
  activity?: ActivityDetails;
  onEdit: (activity: ActivityDetails) => void | undefined;
  onDelete: (activity: ActivityDetails) => void | undefined;
  onDuplicate: (activity: ActivityDetails) => void | undefined | Promise<void> | Promise<Activity>;
  onLinkTransfer?: (activity: ActivityDetails) => void | undefined;
  onUnlinkTransfer?: (activity: ActivityDetails) => void | undefined;
  /** The row's account type: a credit card's refund/credit can become its payment. */
  accountType?: string;
  /**
   * Presents the row menu for touch: a borderless trigger and the app's
   * ActionPalette instead of the dropdown, whose 32px rows and 16px icons are
   * mouse-sized — too small for a menu whose last entry is Delete.
   */
  touch?: boolean;
  /**
   * Opens the touch menu from outside, for a phone row that is held; its own
   * button then shows only on keyboard focus.
   */
  menu?: { open: boolean; onOpenChange: (open: boolean) => void };
  /** Offers the page of the activity's holding. */
  onViewHolding?: () => void;
  /** Starts selecting rows, with this one as the first. */
  onSelect?: () => void;
  /**
   * Keeps the trigger out of the way until its row is hovered or focused, the
   * way the spending table's rows do. Opt-in: the row must carry `group/row`,
   * and a caller that does not — the data grid — would hide the menu for good.
   */
  hoverReveal?: boolean;
}

export function ActivityOperations<TData>({
  row,
  activity: activityProp,
  onEdit,
  onDelete,
  onDuplicate,
  onLinkTransfer,
  onUnlinkTransfer,
  accountType,
  touch = false,
  menu,
  onViewHolding,
  onSelect,
  hoverReveal = false,
}: ActivityOperationsProps<TData>) {
  const { t } = useTranslation();
  const activity = activityProp ?? (row?.original as ActivityDetails);
  const [detailSheetOpen, setDetailSheetOpen] = useState(false);
  const [loanSheetOpen, setLoanSheetOpen] = useState(false);
  const [ownMenuOpen, setOwnMenuOpen] = useState(false);
  const menuOpen = menu?.open ?? ownMenuOpen;
  const setMenuOpen = menu?.onOpenChange ?? setOwnMenuOpen;
  const isTransfer =
    activity.activityType === ActivityType.TRANSFER_IN ||
    activity.activityType === ActivityType.TRANSFER_OUT;
  const isNew = (activity as ActivityDetails & { isNew?: boolean }).isNew === true;
  const canShowTransferActions = isTransfer && !isNew && (onLinkTransfer || onUnlinkTransfer);
  const canConvert = !isNew && !!onLinkTransfer && canConvertToTransfer(activity, accountType);
  // A withdrawal can be counted as a payment on a loan; the sheet checks the account.
  const canPayLoan = activity.activityType === ActivityType.WITHDRAWAL && !isNew;
  const isRelinkDuplicate = !isNew && isRelinkDuplicateActivity(activity);

  /** One definition, rendered as either presentation below. */
  const groups: ActionPaletteGroup[] = [
    {
      items: [
        ...(isRelinkDuplicate
          ? [
              {
                icon: Icons.AlertTriangle,
                label: t("connect:relink.duplicate.reviewMenuItem"),
                onClick: () => setDetailSheetOpen(true),
              },
            ]
          : []),
        {
          icon: Icons.Info,
          label: t("activity:operations.more_details"),
          onClick: () => setDetailSheetOpen(true),
        },
        ...(onViewHolding
          ? [
              {
                icon: Icons.Holdings,
                label: t("activity:operations.view_holding"),
                onClick: onViewHolding,
              },
            ]
          : []),
      ],
    },
    {
      items: [
        { icon: Icons.Pencil, label: t("activity:edit"), onClick: () => onEdit(activity) },
        ...(onSelect
          ? [{ icon: Icons.ListChecks, label: t("common:select"), onClick: onSelect }]
          : []),
        { icon: Icons.Copy, label: t("activity:duplicate"), onClick: () => onDuplicate(activity) },
        ...(canShowTransferActions
          ? activity.sourceGroupId
            ? onUnlinkTransfer
              ? [
                  {
                    icon: Icons.Unlink,
                    label: t("activity:operations.unlink_transfer"),
                    onClick: () => onUnlinkTransfer(activity),
                  },
                ]
              : []
            : onLinkTransfer
              ? [
                  {
                    icon: Icons.Link,
                    label: t("activity:operations.link_transfer"),
                    onClick: () => onLinkTransfer(activity),
                  },
                ]
              : []
          : []),
        ...(canConvert && onLinkTransfer
          ? [
              {
                icon: Icons.ArrowLeftRight,
                label: t("activity:operations.convert_to_transfer"),
                onClick: () => onLinkTransfer(activity),
              },
            ]
          : []),
        ...(canPayLoan
          ? [
              {
                icon: Icons.Link,
                label: t("asset:loanPayments.menu"),
                onClick: () => setLoanSheetOpen(true),
              },
            ]
          : []),
      ],
    },
    {
      items: [
        {
          icon: Icons.Trash,
          label: t("activity:delete"),
          onClick: () => onDelete(activity),
          variant: "destructive" as const,
        },
      ],
    },
  ];

  const trigger = (
    <button
      type="button"
      className={cn(
        menu
          ? PHONE_ROW_MENU_CLASS
          : "hover:bg-muted flex items-center justify-center rounded-md transition-colors",
        menu
          ? undefined
          : touch
            ? "-me-1 size-11 shrink-0"
            : hoverReveal
              ? "h-7 w-7"
              : "h-8 w-8 border",
        // Stays put once the menu is open, or it would vanish the moment the
        // pointer moved off the row and onto the menu itself.
        !touch && hoverReveal && cn("data-popup-open:opacity-100", HOVER_SLOT),
      )}
    >
      <Icons.MoreVertical className="h-4 w-4" />
      <span className="sr-only">{t("activity:open_menu")}</span>
    </button>
  );

  return (
    <>
      {touch ? (
        <ActionPalette
          open={menuOpen}
          onOpenChange={setMenuOpen}
          groups={groups}
          trigger={trigger}
        />
      ) : (
        <DropdownMenu>
          <DropdownMenuTrigger render={trigger} />
          <DropdownMenuContent align="end">
            {groups.map((group, groupIndex) => (
              <Fragment key={groupIndex}>
                {groupIndex > 0 && <DropdownMenuSeparator />}
                {group.items.map((item) => (
                  <DropdownMenuItem
                    key={item.label}
                    className={cn(
                      item.variant === "destructive" &&
                        "text-destructive focus:text-destructive flex cursor-pointer items-center",
                    )}
                    onClick={item.onClick}
                  >
                    <item.icon className="me-2 h-4 w-4" />
                    {item.label}
                  </DropdownMenuItem>
                ))}
              </Fragment>
            ))}
          </DropdownMenuContent>
        </DropdownMenu>
      )}

      <ActivityDetailSheet
        activity={activity}
        open={detailSheetOpen}
        onOpenChange={setDetailSheetOpen}
      />
      {/* Mounted only while open: tables render this menu on every row. */}
      {canPayLoan && loanSheetOpen && (
        <ActivityLoanPaymentSheet
          activity={activity}
          open={loanSheetOpen}
          onOpenChange={setLoanSheetOpen}
        />
      )}
    </>
  );
}
