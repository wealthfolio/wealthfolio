import { getCategoryLabel } from "@/lib/taxonomy-labels";
import { memo, useState } from "react";
import { useTranslation } from "react-i18next";

import type { Account } from "@/lib/types";
import { AccountType } from "@/lib/constants";
import { cn } from "@/lib/utils";
import { Card, Icons, PrivacyAmount, useDateFormatting } from "@wealthfolio/ui";

import { getEffectiveCashActivityType, isCreditCardAccountType } from "../lib/constants";
import {
  getTransactionDisplay,
  getTransferLinkStatus,
  hasPayee,
  textsBesidePayee,
  isTransferCashActivity,
  secondaryTexts,
  type TransactionRowVM,
} from "../lib/transactions-helpers";
import type { PayeeValue } from "../types/payee";
import type { SubscriptionView } from "../types/subscription";
import { ActionPalette } from "@/components/action-palette";
import { canConvertToTransfer } from "@/pages/activity/components/transfer-link-utils";

import { CategoryIcon } from "./category-chips";
import { MakeRecurringSheet, recurringDirection, useRecurringAction } from "./make-recurring";
import { ActivityPayeeButton } from "./payee-picker";
import { QuickCategorizePopover } from "./quick-categorize-popover";
import { SelectionCheckbox } from "./selection-checkbox";
import { QuickEventPopover } from "./quick-event-popover";
import { SavedSubscriptionSheet } from "./subscription-sheet";
import { NEEDS_REVIEW_CARD_CLASS, NeedsReviewMark } from "@/components/needs-review";

interface TransactionCardProps {
  row: TransactionRowVM;
  account: Account | undefined;
  event: { id: string; name: string; eventTypeId: string } | null;
  eventTypeColor: string | null;
  appTimezone?: string;
  /** True when the loaded result set spans more than one account. */
  showAccount: boolean;
  /** False leaves the bank's text out of rows that have a payee or a note. */
  showBankDescription?: boolean;
  /** False leaves out the account balance a row carries. */
  showBalance?: boolean;
  /** Checkboxes only appear once the list is in selection mode. */
  selectionMode: boolean;
  isSelected: boolean;
  onToggleSelect: (id: string) => void;
  onAssignCategory: (activityId: string, taxonomyId: string, categoryId: string) => void;
  onClearCategory: (activityId: string, taxonomyId: string) => void;
  onSetEvent: (activityId: string, eventId: string | null) => void;
  onSetPayee: (activityIds: string[], payee: PayeeValue | null) => void;
  onResumePayee: (activityIds: string[]) => void;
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
 * The meta line's tappable elements. No chip border or padding: on a card this
 * narrow those cost a line of their own, and the table row already shows
 * category and event as plain inline text.
 */
const INLINE =
  "hover:bg-muted/60 inline-flex min-w-0 items-center gap-1 overflow-hidden rounded transition-colors";

function TransactionCardImpl({
  row,
  account,
  event,
  eventTypeColor,
  appTimezone,
  showAccount,
  showBankDescription = true,
  showBalance = true,
  selectionMode,
  isSelected,
  onToggleSelect,
  onAssignCategory,
  onClearCategory,
  onSetEvent,
  onSetPayee,
  onResumePayee,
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
  const { formatTime } = useDateFormatting();
  const [menuOpen, setMenuOpen] = useState(false);

  const { t } = useTranslation();
  const a = row.activity;
  const payee = hasPayee(a) ? a.payee : null;
  const texts = textsBesidePayee(a, payee, showBankDescription);
  const secondary = secondaryTexts(a, payee, texts);
  const payeeButton = (className: string) => (
    <ActivityPayeeButton
      payee={payee}
      suggestedName={a.suggestedPayeeName}
      onSet={(next) => onSetPayee([a.id], next)}
      onResume={a.payeeByHand ? () => onResumePayee([a.id]) : undefined}
      className={className}
      avatarClassName="size-5"
    />
  );
  const { isOutflow, isIncome, isSaving, isNeutral, sign, safeAmount } = getTransactionDisplay(
    a,
    account?.accountType,
  );
  const accountName = account?.name ?? a.accountId;
  const activityType = getEffectiveCashActivityType(a);
  const isTransfer = isTransferCashActivity(a);
  const transferLinkStatus = getTransferLinkStatus(a);
  const canMarkReimbursement =
    isIncome && !isCreditCardAccountType(account?.accountType) && activityType !== "CREDIT";
  // Loans take payments only as withdrawals from a cash account.
  const canPayLoan =
    !!onLoanPayment && activityType === "WITHDRAWAL" && account?.accountType === AccountType.CASH;
  // Minutes only, matching the desktop row — the seconds-bearing formatDateTime
  // is too verbose for a line that now carries just the time and the account.
  const direction = recurringDirection(a);
  const [recurring, setRecurring] = useState<SubscriptionView | "new" | null>(null);
  const recurringAction = useRecurringAction(a, {
    onView: setRecurring,
    onMake: () => setRecurring("new"),
    enabled: menuOpen && !!direction,
  });
  const time = formatTime(a.activityDate, {
    hour: "numeric",
    minute: "numeric",
    ...(appTimezone ? { timeZone: appTimezone } : {}),
  });

  return (
    <Card
      data-state={isSelected ? "selected" : undefined}
      className={cn("relative overflow-hidden p-2.5", row.needsReview && NEEDS_REVIEW_CARD_CLASS)}
    >
      {/* Centred rather than top-aligned: on a two-line card the selection
          control and the row menu read as belonging to the whole row, which is
          also how the investment activity card places them. */}
      <div className="flex items-center gap-2.5">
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
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            {/* See the table row: the amber tint is decorative, so the state
                needs a form that survives both a screen reader and a reader who
                cannot separate the colours. */}
            {row.needsReview && <NeedsReviewMark label={t("spending:transactions.review")} />}
            <span className="text-foreground flex min-w-0 flex-1 text-sm font-medium">
              {payee ? (
                payeeButton("max-w-full")
              ) : (
                <span className="truncate">
                  {/* The form saves no notes as "", which must not leave a blank title. */}
                  {(texts.description ?? texts.note) || (
                    <span className="text-muted-foreground italic">—</span>
                  )}
                </span>
              )}
            </span>
            <span
              className={cn(
                "shrink-0 text-sm font-medium tabular-nums",
                safeAmount === null || isNeutral
                  ? "text-muted-foreground"
                  : isSaving
                    ? "text-[#6B8E54]"
                    : isOutflow
                      ? "text-destructive"
                      : "text-success",
              )}
            >
              {sign}
              {safeAmount === null ? (
                "—"
              ) : (
                <PrivacyAmount value={Math.abs(safeAmount)} currency={a.currency} />
              )}
            </span>
          </div>
          {/* What is not the title: the statement's text under a payee, and
              the user's note when it differs. */}
          {secondary && (
            <p dir="auto" className="text-muted-foreground mt-0.5 truncate text-xs">
              {secondary}
            </p>
          )}

          {/* Everything secondary shares one line: the day heading above owns
              the date, and the category sits inline the way the table row shows
              it rather than in a chip row of its own. */}
          <div className="text-muted-foreground text-2xs mt-0.5 flex items-center gap-1.5">
            <span className="shrink-0">{time}</span>
            <span aria-hidden="true">·</span>
            {isNeutral && row.splitCount === 0 ? (
              <span className="shrink-0">{t("spending:transactions.neutral")}</span>
            ) : row.splitCount > 0 ? (
              <button type="button" className={INLINE} onClick={() => onEditSplits(row)}>
                <Icons.SplitHorizontal className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                <span className="truncate">
                  {t("spending:transactions.splitLines", { count: row.splitCount })}
                </span>
              </button>
            ) : (
              <QuickCategorizePopover
                scope={isIncome ? "income" : isSaving ? "saving" : "expense"}
                selectedCategoryId={row.category?.id ?? null}
                onSelect={(taxonomyId, categoryId) =>
                  onAssignCategory(a.id, taxonomyId, categoryId)
                }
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
                    className={cn(INLINE, "max-w-[55%]")}
                  >
                    {row.category ? (
                      <>
                        {/* A tile is too small to read at this size; the bare icon
                            fits the 16px meta line like the split icon does. */}
                        <span
                          className="shrink-0"
                          style={{ color: row.category.color ?? undefined }}
                          aria-hidden="true"
                        >
                          <CategoryIcon icon={row.category.icon} className="h-3.5 w-3.5" />
                        </span>
                        <span className="truncate">
                          {getCategoryLabel(
                            t,
                            row.category.taxonomyId,
                            row.category.id,
                            row.category.name,
                          )}
                        </span>
                      </>
                    ) : (
                      <span className="inline-flex min-w-0 items-center gap-0.5 italic">
                        <Icons.Plus className="h-3 w-3 shrink-0" aria-hidden="true" />
                        <span className="truncate">{t("spending:transactions.categorize")}</span>
                      </span>
                    )}
                  </button>
                }
              />
            )}

            {showAccount && (
              <>
                <span aria-hidden="true">·</span>
                <span className="min-w-0 flex-1 truncate">{accountName}</span>
              </>
            )}
            {/* Keeps the event slot pinned right when the account is absent. */}
            {!showAccount && <span className="flex-1" />}

            {hasPayee(a) && !payee && payeeButton("shrink-0")}
            <QuickEventPopover
              selectedEventId={event?.id ?? null}
              onSelect={(eventId) => onSetEvent(a.id, eventId)}
              onClear={() => onSetEvent(a.id, null)}
              activityId={a.id}
              defaultDate={a.activityDate ? new Date(a.activityDate) : undefined}
              trigger={
                <button
                  type="button"
                  aria-label={
                    event
                      ? t("spending:transactions.changeEvent", { name: event.name })
                      : t("spending:transactions.tagEvent")
                  }
                  className={cn(INLINE, event && "bg-muted/60 max-w-[45%] rounded-full px-1.5")}
                >
                  {event ? (
                    <>
                      <span
                        className="h-2 w-2 shrink-0 rounded-full"
                        style={{ backgroundColor: eventTypeColor ?? "var(--muted-foreground)" }}
                        aria-hidden="true"
                      />
                      <span className="truncate">{event.name}</span>
                    </>
                  ) : (
                    // Untagged: an icon rather than a chip, so a rarely-used
                    // slot costs a few pixels of width and no height.
                    <Icons.Tag className="h-3 w-3 shrink-0" aria-hidden="true" />
                  )}
                </button>
              }
            />
            {showBalance && a.cashBalance != null && a.cashBalanceCurrency && (
              <span className="shrink-0 tabular-nums">
                {t("activity:table_balance")}{" "}
                <PrivacyAmount value={Number(a.cashBalance)} currency={a.cashBalanceCurrency} />
              </span>
            )}
          </div>
        </div>

        {/* This card only renders on mobile, so the menu is always the touch
            presentation — the dropdown's 32px rows are mouse-sized for a list
            whose last entry is Delete. */}
        <ActionPalette
          open={menuOpen}
          onOpenChange={setMenuOpen}
          groups={[
            {
              items: [
                { icon: Icons.Pencil, label: t("common:edit"), onClick: () => onEdit(row) },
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
              className="hover:bg-muted -me-1 flex h-7 w-7 shrink-0 items-center justify-center rounded-md transition-colors"
              aria-label={t("spending:transactions.rowActions")}
            >
              <Icons.MoreVertical className="h-4 w-4" aria-hidden="true" />
            </button>
          }
        />
      </div>
      {recurring === "new" && direction ? (
        <MakeRecurringSheet activity={a} direction={direction} onClose={() => setRecurring(null)} />
      ) : recurring && recurring !== "new" ? (
        <SavedSubscriptionSheet subscription={recurring} onClose={() => setRecurring(null)} />
      ) : null}
    </Card>
  );
}

export const TransactionCard = memo(TransactionCardImpl);
