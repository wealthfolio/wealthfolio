import { getCategoryLabel } from "@/lib/taxonomy-labels";
import { memo, useState } from "react";
import { useTranslation } from "react-i18next";

import type { Account } from "@/lib/types";
import { AccountType } from "@/lib/constants";
import { cn } from "@/lib/utils";
import { Icons, PrivacyAmount } from "@wealthfolio/ui";

import {
  canChooseSaving,
  getEffectiveCashActivityType,
  isCreditCardAccountType,
} from "../lib/constants";
import {
  amountColorClass,
  getTransactionDisplay,
  getTransferLinkStatus,
  hasPayee,
  textsBesidePayee,
  isTransferCashActivity,
  secondaryTexts,
  type TransactionRowVM,
} from "../lib/transactions-helpers";
import type { SubscriptionView } from "../types/subscription";
import { ActionPalette } from "@/components/action-palette";
import { canConvertToTransfer } from "@/pages/activity/components/transfer-link-utils";

import { CategoryIcon, CategoryIconTile } from "./category-chips";
import { MakeRecurringSheet, recurringDirection, useRecurringAction } from "./make-recurring";
import { PayeeAvatar } from "./payee-avatar";
import { QuickCategorizePopover } from "./quick-categorize-popover";
import { SelectionCheckbox } from "@/components/selection-checkbox";
import { SavedSubscriptionSheet } from "./subscription-sheet";
import { NeedsReviewMark } from "@/components/needs-review";
import { PHONE_ROW_MENU_CLASS, PhoneListRow } from "@/components/phone-list";

interface TransactionCardProps {
  row: TransactionRowVM;
  account: Account | undefined;
  event: { id: string; name: string; eventTypeId: string } | null;
  eventTypeColor: string | null;
  /** True when the loaded result set spans more than one account. */
  showAccount: boolean;
  /** False leaves the bank's text out of rows that have a payee or a note. */
  showBankDescription?: boolean;
  /** False leaves out the account balance a row carries. */
  showBalance?: boolean;
  /** The first and last rows round the corners they share with the day's card. */
  isFirstOfDay?: boolean;
  isLastOfDay?: boolean;
  /** Checkboxes only appear once the list is in selection mode. */
  selectionMode: boolean;
  isSelected: boolean;
  onToggleSelect: (id: string) => void;
  /** Starts selecting, with this row as the first one. */
  onStartSelecting?: (id: string) => void;
  onSavingChange?: (categoryId: string | null) => void;
  onAssignCategory: (activityId: string, taxonomyId: string, categoryId: string) => void;
  onClearCategory: (activityId: string, taxonomyId: string) => void;
  onMarkReimbursement: (row: TransactionRowVM) => void;
  onEditSplits: (row: TransactionRowVM) => void;
  onEdit: (row: TransactionRowVM) => void;
  onDuplicate: (row: TransactionRowVM) => void;
  onDelete: (row: TransactionRowVM) => void;
  onLinkTransfer?: (row: TransactionRowVM) => void;
  onUnlinkTransfer?: (row: TransactionRowVM) => void;
  /** Count a withdrawal as a loan payment, or stop counting it. */
  onLoanPayment?: (row: TransactionRowVM) => void;
  /** Clear a row's needs-review flag without opening the form. */
  onApprove?: (row: TransactionRowVM) => void;
}

/**
 * The meta line's one control. It reads as plain text, so its touch area reaches
 * past the text into the padding below it, and never up towards the name: a phone
 * snaps a near tap to the closest button.
 */
const INLINE =
  "relative inline-flex min-w-0 items-center gap-1 rounded after:absolute after:inset-x-0 after:top-0 after:-bottom-2.5";

/** One transaction in the phone list, drawn on the card its day shares. */
function TransactionCardImpl({
  row,
  account,
  event,
  eventTypeColor,
  showAccount,
  showBankDescription = true,
  showBalance = true,
  isFirstOfDay = true,
  isLastOfDay = true,
  selectionMode,
  isSelected,
  onToggleSelect,
  onStartSelecting,
  onSavingChange,
  onAssignCategory,
  onClearCategory,
  onMarkReimbursement,
  onEditSplits,
  onEdit,
  onDuplicate,
  onDelete,
  onLinkTransfer,
  onUnlinkTransfer,
  onLoanPayment,
  onApprove,
}: TransactionCardProps) {
  const [menuOpen, setMenuOpen] = useState(false);

  const { t } = useTranslation();
  const a = row.activity;
  const payee = hasPayee(a) ? a.payee : null;
  const texts = textsBesidePayee(a, payee, showBankDescription);
  const secondary = secondaryTexts(a, payee, texts);
  const display = getTransactionDisplay(a, account?.accountType);
  const { isIncome, isSaving, isNeutral, sign, safeAmount } = display;
  const accountName = account?.name ?? a.accountId;
  const activityType = getEffectiveCashActivityType(a);
  const isTransfer = isTransferCashActivity(a);
  const transferLinkStatus = getTransferLinkStatus(a);
  const canMarkReimbursement =
    isIncome && !isCreditCardAccountType(account?.accountType) && activityType !== "CREDIT";
  // Loans take payments only as withdrawals from a cash account.
  const canPayLoan =
    !!onLoanPayment && activityType === "WITHDRAWAL" && account?.accountType === AccountType.CASH;
  const direction = recurringDirection(a);
  const [recurring, setRecurring] = useState<SubscriptionView | "new" | null>(null);
  const recurringAction = useRecurringAction(a, {
    onView: setRecurring,
    onMake: () => setRecurring("new"),
    enabled: menuOpen && !!direction,
  });
  const category = row.category ? (
    <>
      {/* Without a payee the row already leads with this icon. */}
      {payee && (
        <span
          className="shrink-0"
          style={{ color: row.category.color ?? undefined }}
          aria-hidden="true"
        >
          <CategoryIcon icon={row.category.icon} className="size-3.5" />
        </span>
      )}
      <span className="truncate">
        {getCategoryLabel(t, row.category.taxonomyId, row.category.id, row.category.name)}
      </span>
    </>
  ) : (
    <span className="inline-flex min-w-0 items-center gap-0.5 italic">
      <Icons.Plus className="h-3 w-3 shrink-0" aria-hidden="true" />
      <span className="truncate">{t("spending:transactions.categorize")}</span>
    </span>
  );
  const splits = (
    <>
      <Icons.SplitHorizontal className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
      <span className="truncate">
        {t("spending:transactions.splitLines", { count: row.splitCount })}
      </span>
    </>
  );
  return (
    <PhoneListRow
      isFirst={isFirstOfDay}
      isLast={isLastOfDay}
      needsReview={row.needsReview}
      isSelected={isSelected}
      isMenuOpen={menuOpen}
      onTap={() => (selectionMode ? onToggleSelect(a.id) : onEdit(row))}
      onHold={selectionMode ? undefined : () => setMenuOpen(true)}
    >
      {selectionMode && (
        <SelectionCheckbox
          checked={isSelected}
          onCheckedChange={() => onToggleSelect(a.id)}
          aria-label={
            isSelected ? t("spending:transactions.deselect") : t("spending:transactions.select")
          }
          className="shrink-0"
        />
      )}
      {payee ? (
        <PayeeAvatar payee={payee} className="size-7" />
      ) : isTransfer ? (
        <span
          className="bg-muted text-muted-foreground flex size-7 shrink-0 items-center justify-center rounded-full"
          aria-hidden="true"
        >
          <Icons.ArrowLeftRight className="size-3.5" />
        </span>
      ) : (
        <CategoryIconTile
          icon={row.category?.icon ?? null}
          color={row.category?.color ?? null}
          className="size-7 rounded-full"
        />
      )}
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          {/* See the table row: the amber tint is decorative, so the state
                needs a form that survives both a screen reader and a reader who
                cannot separate the colours. */}
          {row.needsReview && <NeedsReviewMark label={t("spending:transactions.review")} />}
          <span
            dir="auto"
            className="text-foreground min-w-0 flex-1 truncate text-sm font-medium rtl:text-right"
          >
            {payee
              ? payee.name
              : // The form saves no notes as "", which must not leave a blank title.
                (texts.description ?? texts.note) || (
                  <span className="text-muted-foreground italic">—</span>
                )}
          </span>
          <span
            className={cn("shrink-0 text-sm font-medium tabular-nums", amountColorClass(display))}
          >
            {/* In a right-to-left page the sign stays in front of its amount. */}
            <bdi>
              {sign}
              {safeAmount === null ? (
                "—"
              ) : (
                <PrivacyAmount value={Math.abs(safeAmount)} currency={a.currency} />
              )}
            </bdi>
          </span>
        </div>
        {/* What is not the title: the statement's text under a payee, and
              the user's note when it differs. */}
        {secondary && (
          <p dir="auto" className="text-muted-foreground mt-0.5 truncate text-xs rtl:text-right">
            {secondary}
          </p>
        )}

        {/* Everything secondary shares one line. The date is the day
              heading's, and the time is in the transaction itself. */}
        <div className="text-muted-foreground mt-0.5 flex items-center gap-1.5 text-xs">
          {isNeutral && row.splitCount === 0 ? (
            <span className="shrink-0">{t("spending:transactions.neutral")}</span>
          ) : selectionMode ? (
            // No controls while selecting: a tap anywhere on the row selects it.
            <span className="inline-flex max-w-[60%] min-w-0 shrink-0 items-center gap-1">
              {row.splitCount > 0 ? splits : category}
            </span>
          ) : row.splitCount > 0 ? (
            <button type="button" className={INLINE} onClick={() => onEditSplits(row)}>
              {splits}
            </button>
          ) : (
            <QuickCategorizePopover
              onSavingChange={canChooseSaving(a, account?.accountType) ? onSavingChange : undefined}
              scope={isIncome ? "income" : isSaving ? "saving" : "expense"}
              selectedCategoryId={row.category?.id ?? null}
              onSelect={(taxonomyId, categoryId) => onAssignCategory(a.id, taxonomyId, categoryId)}
              onClear={() => row.category && onClearCategory(a.id, row.category.taxonomyId)}
              trigger={
                <button
                  type="button"
                  aria-label={
                    row.category
                      ? t("spending:transactions.changeCategory", {
                          name: getCategoryLabel(
                            t,
                            row.category.taxonomyId,
                            row.category.id,
                            row.category.name,
                          ),
                        })
                      : t("spending:transactions.assignCategory")
                  }
                  className={cn(INLINE, "max-w-[60%] shrink-0")}
                >
                  {category}
                </button>
              }
            />
          )}

          {showAccount && (
            <>
              <span aria-hidden="true">·</span>
              <span className="min-w-0 truncate">{accountName}</span>
            </>
          )}
          {event && (
            <>
              <span aria-hidden="true">·</span>
              <span className="inline-flex min-w-0 items-center gap-1">
                <span
                  className="size-1.5 shrink-0 rounded-full"
                  style={{ backgroundColor: eventTypeColor ?? "var(--muted-foreground)" }}
                  aria-hidden="true"
                />
                <span className="truncate">{event.name}</span>
              </span>
            </>
          )}
          {showBalance && a.cashBalance != null && a.cashBalanceCurrency && (
            <span className="ms-auto shrink-0 tabular-nums">
              {t("activity:table_balance")}{" "}
              <PrivacyAmount value={Number(a.cashBalance)} currency={a.cashBalanceCurrency} />
            </span>
          )}
        </div>
      </div>

      {/* The dropdown's 32px rows are mouse-sized for a list whose last entry is
          Delete, so the menu is the touch one. */}
      <ActionPalette
        open={menuOpen}
        onOpenChange={setMenuOpen}
        groups={[
          {
            items: [
              { icon: Icons.Pencil, label: t("common:edit"), onClick: () => onEdit(row) },
              ...(onStartSelecting
                ? [
                    {
                      icon: Icons.ListChecks,
                      label: t("common:select"),
                      onClick: () => onStartSelecting(a.id),
                    },
                  ]
                : []),
              ...(onApprove && row.needsReview
                ? [
                    {
                      icon: Icons.Check,
                      label: t("spending:transactions.approve"),
                      onClick: () => onApprove(row),
                    },
                  ]
                : []),
              ...(canMarkReimbursement
                ? [
                    {
                      icon: Icons.RefreshCw,
                      label: t("spending:transactions.markReimbursement"),
                      onClick: () => onMarkReimbursement(row),
                    },
                  ]
                : []),
              ...(!isNeutral
                ? [
                    {
                      icon: Icons.SplitHorizontal,
                      label: t("spending:transactions.splitTransaction"),
                      onClick: () => onEditSplits(row),
                    },
                  ]
                : []),
              ...(direction ? [{ icon: Icons.RefreshCw, ...recurringAction }] : []),
              {
                icon: Icons.Copy,
                label: t("spending:transactions.duplicate"),
                onClick: () => onDuplicate(row),
              },
              ...(isTransfer && transferLinkStatus === "linked" && onUnlinkTransfer
                ? [
                    {
                      icon: Icons.Unlink,
                      label: t("spending:transactions.unlinkTransfer"),
                      onClick: () => onUnlinkTransfer(row),
                    },
                  ]
                : []),
              ...(isTransfer && transferLinkStatus !== "linked" && onLinkTransfer
                ? [
                    {
                      icon: Icons.Link,
                      label: t("spending:transactions.linkTransfer"),
                      onClick: () => onLinkTransfer(row),
                    },
                  ]
                : []),
              ...(onLinkTransfer && canConvertToTransfer(a, account?.accountType)
                ? [
                    {
                      icon: Icons.ArrowLeftRight,
                      label: t("spending:transactions.convertToTransfer"),
                      onClick: () => onLinkTransfer(row),
                    },
                  ]
                : []),
              ...(canPayLoan
                ? [
                    {
                      icon: Icons.Link,
                      label: t("asset:loanPayments.menu"),
                      onClick: () => onLoanPayment(row),
                    },
                  ]
                : []),
            ],
          },
          {
            items: [
              {
                icon: Icons.Trash,
                label: t("common:delete"),
                onClick: () => onDelete(row),
                variant: "destructive" as const,
              },
            ],
          },
        ]}
        trigger={
          <button
            type="button"
            className={PHONE_ROW_MENU_CLASS}
            aria-label={t("spending:transactions.rowActions")}
          >
            <Icons.MoreVertical className="h-4 w-4" aria-hidden="true" />
          </button>
        }
      />
      {recurring === "new" && direction ? (
        <MakeRecurringSheet activity={a} direction={direction} onClose={() => setRecurring(null)} />
      ) : recurring && recurring !== "new" ? (
        <SavedSubscriptionSheet subscription={recurring} onClose={() => setRecurring(null)} />
      ) : null}
    </PhoneListRow>
  );
}

export const TransactionCard = memo(TransactionCardImpl);
