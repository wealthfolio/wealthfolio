import { memo, type Ref } from "react";
import { useTranslation } from "react-i18next";

import { SELECTION_SLOT } from "@/lib/hover-slot";
import { cn } from "@/lib/utils";
import { DayHeaderRow, DayHeading } from "@/components/day-header";
import { Checkbox, PrivacyAmount, TableCell, useDateFormatting } from "@wealthfolio/ui";

import { useShortDayLabel } from "../hooks/use-short-day-label";
import {
  DEFAULT_TRANSACTION_COLUMNS,
  type TransactionColumnId,
} from "../hooks/use-transaction-list-columns";
import type { TransactionDayGroup } from "../lib/transactions-helpers";

/** The day's date, formatted in the app timezone the rows were bucketed by. */
function useDayLabel(group: TransactionDayGroup, appTimezone?: string): string {
  const { formatDate } = useDateFormatting();
  return formatDate(group.date, {
    weekday: "long",
    month: "short",
    day: "numeric",
    year: "numeric",
    ...(appTimezone ? { timeZone: appTimezone } : {}),
  });
}

/**
 * The day's net. Scaffolding, not data: it stays quiet so it never competes
 * with the row amounts under it, and needs no visible label in the amount
 * column — a number there can only be the day's total. Anywhere else, such as
 * above the balances, `showLabel` says what it is.
 *
 * The word is carried by visually-hidden text rather than an `aria-label`,
 * which a bare span silently drops: its implicit role is `generic`, and that
 * role prohibits naming, so the total would be announced as a lone number
 * indistinguishable from a row amount.
 */
function DayNet({ group, showLabel }: { group: TransactionDayGroup; showLabel?: boolean }) {
  const { t } = useTranslation();
  if (!group.net) return null;
  return (
    <span className="text-muted-foreground text-xs whitespace-nowrap tabular-nums">
      <span className={showLabel ? "me-1.5" : "sr-only"}>{t("spending:txTab.net")}</span>
      {/* In a right-to-left page the sign stays in front of its amount. */}
      <bdi>
        {group.net.amount < 0 ? "-" : "+"}
        <PrivacyAmount value={Math.abs(group.net.amount)} currency={group.net.currency} />
      </bdi>
    </span>
  );
}

interface TransactionDayHeaderProps {
  group: TransactionDayGroup;
  appTimezone?: string;
  /** True when every row in the day is selected, "indeterminate" when only some are. */
  selectionState: boolean | "indeterminate";
  onToggleDay: (group: TransactionDayGroup) => void;
  /**
   * Suppresses the count and net. Set for the trailing group while more pages
   * are pending, since that day is still missing rows.
   */
  isPartial: boolean;
  /** The table's visible columns, in order. */
  columns?: readonly TransactionColumnId[];
  /**
   * Virtualizer wiring: it measures the rendered header through the ref and
   * identifies it by `data-index`. Both are unset when the list renders
   * unvirtualized.
   */
  ref?: Ref<HTMLElement>;
  "data-index"?: number;
}

function TransactionDayHeaderImpl({
  ref,
  "data-index": dataIndex,
  group,
  appTimezone,
  selectionState,
  onToggleDay,
  isPartial,
  columns = DEFAULT_TRANSACTION_COLUMNS,
}: TransactionDayHeaderProps) {
  const { t } = useTranslation();
  const label = useDayLabel(group, appTimezone);
  const heading = (
    <div className="flex items-baseline gap-2">
      <DayHeading
        label={label}
        count={group.items.length}
        isPartial={isPartial}
        countLabel={(count) => t("spending:txTab.dayCount", { count })}
      />
    </div>
  );
  // The net lines up with the amounts while the name column, which takes the table's spare
  // width, leaves the date room before them. Otherwise it goes to the end of the row.
  const amountIndex = columns.indexOf("amount");
  const alignsNet = columns.slice(0, amountIndex).includes("name");
  const net = !isPartial && <DayNet group={group} showLabel={!alignsNet} />;
  const columnsAfter = columns.length - amountIndex - 1;

  return (
    <DayHeaderRow ref={ref as Ref<HTMLTableRowElement>} data-index={dataIndex}>
      <TableCell className="relative px-3 py-1.5">
        <Checkbox
          checked={selectionState === true}
          indeterminate={selectionState === "indeterminate"}
          onCheckedChange={() => onToggleDay(group)}
          aria-label={
            selectionState === true
              ? t("spending:txTab.deselectDay", { date: label })
              : t("spending:txTab.selectDay", { date: label })
          }
          className={SELECTION_SLOT}
        />
      </TableCell>
      {alignsNet ? (
        <>
          <TableCell colSpan={amountIndex} className="px-3 py-1.5">
            {heading}
          </TableCell>
          <TableCell className="w-28 px-3 py-1.5 text-end">{net}</TableCell>
          {columnsAfter > 0 && <TableCell colSpan={columnsAfter} className="px-3 py-1.5" />}
        </>
      ) : (
        <TableCell colSpan={columns.length} className="px-3 py-1.5">
          <div className="flex items-baseline justify-between gap-2">
            {heading}
            {net}
          </div>
        </TableCell>
      )}
      <TableCell className="px-3 py-1.5" />
    </DayHeaderRow>
  );
}

export const TransactionDayHeader = memo(TransactionDayHeaderImpl);

function TransactionDayHeadingImpl({
  group,
  appTimezone,
  isPartial,
  isFirst = false,
}: Pick<TransactionDayHeaderProps, "group" | "appTimezone" | "isPartial"> & {
  /** The list's first day, which needs no gap from a day before it. */
  isFirst?: boolean;
}) {
  const dayLabel = useShortDayLabel(appTimezone);

  return (
    // No per-day checkbox here: it sat left of the rows' own checkboxes rather
    // than in line with them, and selecting a whole day is already covered by
    // the list's select-all control.
    <div className={cn("flex items-baseline gap-2 px-3 pb-1.5", !isFirst && "pt-4")}>
      <span className="text-foreground text-xs font-medium whitespace-nowrap">
        {dayLabel(group.key)}
      </span>
      <span className="ms-auto">{!isPartial && <DayNet group={group} />}</span>
    </div>
  );
}

/**
 * The same day header for the mobile card list, which is a plain stack rather
 * than a table and so cannot host the row version.
 */
export const TransactionDayHeading = memo(TransactionDayHeadingImpl);
