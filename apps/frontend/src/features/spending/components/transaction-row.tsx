import { canChooseSaving } from "../lib/constants";
import { getCategoryLabel } from "@/lib/taxonomy-labels";
import { Fragment, memo, type ReactNode, type Ref } from "react";
import { useTranslation } from "react-i18next";

import type { Account } from "@/lib/types";
import { TruncatedText } from "@/components/truncated-text";
import { HOVER_SLOT, SELECTION_SLOT } from "@/lib/hover-slot";
import { isRowBodyClick } from "@/lib/row-click";
import { cn } from "@/lib/utils";
import {
  Checkbox,
  Icons,
  PrivacyAmount,
  TableCell,
  TableRow,
  useDateFormatting,
} from "@wealthfolio/ui";

import {
  amountColorClass,
  getTransactionDisplay,
  hasPayee,
  textsBesidePayee,
  type TransactionRowVM,
} from "../lib/transactions-helpers";
import {
  DEFAULT_TRANSACTION_COLUMNS,
  type TransactionColumnId,
} from "../hooks/use-transaction-list-columns";
import type { PayeeValue } from "../types/payee";
import { CategoryIconTile } from "./category-chips";
import { ActivityPayeeButton } from "./payee-picker";
import { QuickCategorizePopover } from "./quick-categorize-popover";
import { QuickEventPopover } from "./quick-event-popover";
import { TransactionRowActions } from "./transaction-row-actions";
import { NEEDS_REVIEW_ROW_CLASS, NeedsReviewIcon } from "@/components/needs-review";

interface TransactionRowProps {
  row: TransactionRowVM;
  account: Account | undefined;
  event: { id: string; name: string; eventTypeId: string } | null;
  eventTypeColor: string | null;
  appTimezone?: string;
  /** True when the loaded result set spans more than one account. */
  showAccount: boolean;
  /** False leaves the bank's text out of rows that have a payee or a note. */
  showBankDescription?: boolean;
  /** The visible columns, in order. */
  columns?: readonly TransactionColumnId[];
  isSelected: boolean;
  onToggleSelect: (id: string) => void;
  onSavingChange?: (categoryId: string | null) => void;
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
  /**
   * Virtualizer wiring: it measures the rendered row through the ref and
   * identifies it by `data-index`. Both are unset when the list renders
   * unvirtualized.
   */
  ref?: Ref<HTMLTableRowElement>;
  "data-index"?: number;
}

/** Shown only on row hover/focus, so an unset slot costs nothing at rest. */
function TransactionRowImpl({
  ref,
  "data-index": dataIndex,
  row,
  account,
  event,
  eventTypeColor,
  appTimezone,
  showAccount,
  showBankDescription = true,
  columns = DEFAULT_TRANSACTION_COLUMNS,
  isSelected,
  onToggleSelect,
  onSavingChange,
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
}: TransactionRowProps) {
  const { formatTime } = useDateFormatting();

  const { t } = useTranslation();
  const a = row.activity;
  const payee = hasPayee(a) ? a.payee : null;
  const texts = textsBesidePayee(a, payee, showBankDescription);
  const display = getTransactionDisplay(a, account?.accountType);
  const { isIncome, isSaving, isNeutral, sign, safeAmount } = display;
  const accountName = account?.name ?? a.accountId;
  const rowAriaLabel = isSelected
    ? t("spending:transactions.deselect")
    : t("spending:transactions.select");
  const time = formatTime(a.activityDate, {
    hour: "numeric",
    minute: "numeric",
    ...(appTimezone ? { timeZone: appTimezone } : {}),
  });

  const cells: Record<TransactionColumnId, ReactNode> = {
    time: (
      <TableCell className="text-muted-foreground hidden w-20 px-3 py-2 text-xs whitespace-nowrap tabular-nums md:table-cell">
        {time}
      </TableCell>
    ),
    // `max-w-0` hands this column whatever width the fixed-width columns
    // leave over, instead of letting a long note stretch the table. It has
    // to be `!important`: globals.css sets `max-width: 100vw` on every
    // element at or below 1024px from outside any layer, which beats a
    // plain utility and would let the note run to the viewport edge.
    name: (
      <TableCell className="max-w-0! px-3 py-2">
        <div className="flex items-center gap-2">
          {row.needsReview && <NeedsReviewIcon label={t("spending:transactions.review")} />}
          {hasPayee(a) && (
            <ActivityPayeeButton
              payee={payee}
              suggestedName={a.suggestedPayeeName}
              onSet={(next) => onSetPayee([a.id], next)}
              onResume={a.payeeByHand ? () => onResumePayee([a.id]) : undefined}
              className="-mx-1 max-w-[50%] shrink-0 px-1 text-sm font-medium"
              avatarClassName="size-5"
              emptyClassName={cn("mx-0", HOVER_SLOT)}
            />
          )}
          {texts.description || texts.note ? (
            <TruncatedText
              text={texts.description ?? texts.note ?? ""}
              className={cn("text-sm", payee && "text-muted-foreground")}
            />
          ) : (
            !payee && <span className="text-muted-foreground text-sm italic">—</span>
          )}
          {texts.description && texts.note && (
            <TruncatedText text={texts.note} className="text-muted-foreground text-xs" />
          )}
          {showAccount && (
            <span className="text-muted-foreground max-w-[8rem] shrink-0 truncate text-xs">
              {accountName}
            </span>
          )}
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
                className={cn(
                  "hover:bg-muted/60 inline-flex shrink-0 items-center gap-1.5 rounded-full transition-colors",
                  event ? "bg-muted/60 max-w-[10rem] px-2 py-0.5" : cn("px-1", HOVER_SLOT),
                )}
              >
                {event ? (
                  <>
                    <span
                      className="h-2 w-2 shrink-0 rounded-full"
                      style={{ backgroundColor: eventTypeColor ?? "var(--muted-foreground)" }}
                      aria-hidden="true"
                    />
                    <span className="truncate text-xs">{event.name}</span>
                  </>
                ) : (
                  <Icons.Tag className="text-muted-foreground h-3.5 w-3.5" aria-hidden="true" />
                )}
              </button>
            }
          />
        </div>
      </TableCell>
    ),
    category: (
      <TableCell className="hidden w-44 px-3 py-2 sm:table-cell">
        {isNeutral && row.splitCount === 0 ? (
          <span className="text-muted-foreground text-xs">
            {t("spending:transactions.neutral")}
          </span>
        ) : row.splitCount > 0 ? (
          <button
            type="button"
            className="hover:bg-muted/60 -mx-1 inline-flex max-w-full items-center gap-1.5 rounded-md px-1.5 py-0.5 text-start transition-colors"
            onClick={() => onEditSplits(row)}
          >
            <Icons.SplitHorizontal className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            <span className="truncate text-sm">
              {t("spending:transactions.splitLines", { count: row.splitCount })}
            </span>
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
                className="hover:bg-muted/60 -mx-1 inline-flex max-w-full items-center gap-1.5 rounded-md px-1.5 py-0.5 text-start transition-colors"
              >
                {row.category ? (
                  <>
                    {/* h-5 matches the text-sm line height, so the row keeps its height. */}
                    <CategoryIconTile
                      icon={row.category.icon}
                      color={row.category.color}
                      className="h-5 w-5"
                      iconClassName="h-3 w-3"
                    />
                    <span className="truncate text-sm">
                      {getCategoryLabel(
                        t,
                        row.category.taxonomyId,
                        row.category.id,
                        row.category.name,
                      )}
                    </span>
                  </>
                ) : (
                  <span className="text-muted-foreground inline-flex items-center gap-1 text-xs italic">
                    <Icons.Plus className="h-3 w-3" aria-hidden="true" />
                    {t("spending:transactions.categorize")}
                  </span>
                )}
              </button>
            }
          />
        )}
      </TableCell>
    ),
    amount: (
      <TableCell
        className={cn(
          "w-28 whitespace-nowrap px-3 py-2 text-end text-sm font-medium tabular-nums",
          amountColorClass(display),
        )}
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
      </TableCell>
    ),
    balance: (
      <TableCell className="text-muted-foreground hidden w-28 px-3 py-2 text-end text-sm whitespace-nowrap tabular-nums sm:table-cell">
        {a.cashBalance != null && a.cashBalanceCurrency && (
          <PrivacyAmount value={Number(a.cashBalance)} currency={a.cashBalanceCurrency} />
        )}
      </TableCell>
    ),
  };

  return (
    <TableRow
      ref={ref}
      data-index={dataIndex}
      data-state={isSelected ? "selected" : undefined}
      className={cn("group/row cursor-pointer", row.needsReview && NEEDS_REVIEW_ROW_CLASS)}
      onClick={(e) => isRowBodyClick(e) && onEdit(row)}
    >
      <TableCell className="w-10 px-3 py-2" data-row-click-ignore>
        <Checkbox
          checked={isSelected}
          onCheckedChange={() => onToggleSelect(a.id)}
          aria-label={rowAriaLabel}
          className={SELECTION_SLOT}
        />
      </TableCell>
      {columns.map((id) => (
        <Fragment key={id}>{cells[id]}</Fragment>
      ))}
      <TableCell className="w-10 px-3 py-2" data-row-click-ignore>
        <TransactionRowActions
          row={row}
          account={account}
          onMarkReimbursement={onMarkReimbursement}
          onEditSplits={onEditSplits}
          onEdit={onEdit}
          onDuplicate={onDuplicate}
          onDelete={onDelete}
          onLinkTransfer={onLinkTransfer}
          onUnlinkTransfer={onUnlinkTransfer}
          onLoanPayment={onLoanPayment}
          onApprove={onApprove}
        />
      </TableCell>
    </TableRow>
  );
}

export const TransactionRow = memo(TransactionRowImpl);
