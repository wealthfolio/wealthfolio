import { useQuery } from "@tanstack/react-query";

import { searchActivities } from "@/adapters";
import { QueryKeys } from "@/lib/query-keys";
import type { ActivityDetails } from "@/lib/types";
import { formatDate } from "@/lib/utils";
import { PrivacyAmount, useDateFormatting } from "@wealthfolio/ui";

import { liabilityAccountId } from "./utils";

const PAGE_SIZE = 500;

/** Activity types that bring money in, so they lower what is owed on a card or margin loan. */
const INFLOW_TYPES = new Set(["DEPOSIT", "CREDIT", "INTEREST", "TRANSFER_IN", "DIVIDEND", "SELL"]);

/** The account behind a credit-card or borrowing key, or null for other liabilities. */
export const cardAccountId = liabilityAccountId;

/** Cash the activity moved: its amount, or for a trade without one, quantity × price + fee. */
function cashAmount(activity: ActivityDetails): number {
  const amount = Number(activity.amount ?? NaN);
  if (Number.isFinite(amount) && amount !== 0) return Math.abs(amount);
  const quantity = Number(activity.quantity ?? 0);
  const price = Number(activity.unitPrice ?? 0);
  const fee = Number(activity.fee ?? 0);
  const value = Math.abs(quantity * price) + (Number.isFinite(fee) ? fee : 0);
  return Number.isFinite(value) ? value : 0;
}

export interface PeriodTransaction {
  id: string;
  date: string;
  description: string;
  /** Change to what is owed: positive for a charge, negative for a payment or credit. */
  owedChange: number;
  currency: string;
}

function toTransaction(activity: ActivityDetails): PeriodTransaction {
  const amount = cashAmount(activity);
  const date = typeof activity.date === "string" ? activity.date : activity.date.toISOString();
  return {
    id: activity.id,
    date: date.slice(0, 10),
    description:
      activity.description?.trim() ||
      activity.comment?.trim() ||
      activity.assetName ||
      activity.activityType,
    owedChange: INFLOW_TYPES.has(activity.activityType) ? -amount : amount,
    currency: activity.currency,
  };
}

/**
 * A credit card's transactions from `dateFrom` (all history when undefined) through
 * `dateTo`, newest first.
 */
export function usePeriodTransactions(
  accountId: string | null,
  dateFrom: string | undefined,
  dateTo: string | undefined,
) {
  return useQuery({
    queryKey: [QueryKeys.ACTIVITIES, "periodTransactions", accountId, dateFrom, dateTo],
    queryFn: async () => {
      const activities: ActivityDetails[] = [];
      for (let page = 0; ; page += 1) {
        const response = await searchActivities(
          page,
          PAGE_SIZE,
          { accountIds: accountId ? [accountId] : [], dateFrom, dateTo },
          "",
          { id: "date", desc: true },
        );
        activities.push(...response.data);
        if (response.data.length < PAGE_SIZE) break;
      }
      return activities.map(toTransaction);
    },
    enabled: Boolean(accountId),
  });
}

/** The largest transactions by size, for a short preview. */
export function largestTransactions(
  transactions: PeriodTransaction[],
  limit: number,
): PeriodTransaction[] {
  return [...transactions]
    .sort((a, b) => Math.abs(b.owedChange) - Math.abs(a.owedChange))
    .slice(0, limit);
}

export function TransactionRow({ transaction }: { transaction: PeriodTransaction }) {
  const dateFormatting = useDateFormatting();
  const isCharge = transaction.owedChange > 0;
  return (
    <div
      className="flex items-center justify-between gap-3 py-1.5"
      data-testid="period-transaction"
    >
      <div className="min-w-0">
        <p className="text-foreground/90 truncate text-sm">{transaction.description}</p>
        <p className="text-muted-foreground text-xs">
          {formatDate(transaction.date, dateFormatting)}
        </p>
      </div>
      <span
        className={`shrink-0 text-sm tabular-nums ${isCharge ? "text-destructive" : "text-success"}`}
      >
        {isCharge ? "+" : "−"}
        <PrivacyAmount value={Math.abs(transaction.owedChange)} currency={transaction.currency} />
      </span>
    </div>
  );
}
