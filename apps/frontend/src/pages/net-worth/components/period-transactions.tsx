import { useQuery } from "@tanstack/react-query";

import { getExchangeRatesForDates, searchActivities } from "@/adapters";
import { QueryKeys } from "@/lib/query-keys";
import type { ActivityDetails } from "@/lib/types";
import { calculateActivityCashImpact } from "@/lib/activity-utils";
import { useSettingsContext } from "@/lib/settings-provider";
import { formatDateISO, formatDateTime } from "@/lib/utils";
import { PrivacyAmount, useDateFormatting } from "@wealthfolio/ui";

import { CREDIT_CARD_KEY_PREFIX, liabilityAccountId } from "./utils";

const PAGE_SIZE = 500;

/** The account behind a credit-card or borrowing key, or null for other liabilities. */
export const cardAccountId = liabilityAccountId;

export interface PeriodTransaction {
  id: string;
  /** The activity's full timestamp, so the row shows the day in the app timezone. */
  date: string;
  description: string;
  /** Change to what is owed: positive for a charge, negative for a payment or credit. */
  owedChange: number;
  currency: string;
  /**
   * `owedChange` in the currency all of the period's transactions are compared in, for
   * ranking only. Equal to `owedChange` when no exchange rate is known.
   */
  comparableChange: number;
}

/**
 * Converts an activity into its effect on what is owed. Uses the same cash rules as the
 * activity ledger (`calculateActivityCashImpact`): voided and pending rows, splits,
 * reinvested income and security transfers move no cash, card interest is a charge, and
 * a sale whose costs exceed its proceeds takes cash out. Rows that move no cash are left out.
 */
export function toPeriodTransaction(
  activity: ActivityDetails,
  isCreditCard: boolean,
): PeriodTransaction | null {
  const cashImpact = calculateActivityCashImpact(activity, isCreditCard);
  if (cashImpact === 0) return null;
  return {
    id: activity.id,
    date: activity.date,
    description:
      activity.description?.trim() ||
      activity.comment?.trim() ||
      activity.assetName ||
      activity.activityType,
    owedChange: -cashImpact,
    currency: activity.currency,
    comparableChange: -cashImpact,
  };
}

/**
 * Sets `comparableChange` when the transactions are in several currencies, with one rate per
 * currency (that of `date`), so their sizes can be compared. A failed lookup keeps the native
 * amounts: it only affects which rows the preview picks.
 */
export async function withComparableChanges(
  transactions: PeriodTransaction[],
  date: string,
): Promise<PeriodTransaction[]> {
  const [target, ...others] = new Set(transactions.map((transaction) => transaction.currency));
  if (others.length === 0) return transactions;
  const rates = await getExchangeRatesForDates(
    others.map((fromCurrency) => ({ fromCurrency, toCurrency: target, date })),
  ).catch(() => []);
  const rateByCurrency = new Map(rates.map(({ fromCurrency, rate }) => [fromCurrency, rate]));
  return transactions.map((transaction) => ({
    ...transaction,
    comparableChange: transaction.owedChange * (rateByCurrency.get(transaction.currency) ?? 1),
  }));
}

/**
 * The transactions of the credit card or margin account behind `liabilityKey` from
 * `dateFrom` (all history when undefined) through `dateTo`, newest first.
 */
export function usePeriodTransactions(
  liabilityKey: string | null,
  dateFrom: string | undefined,
  dateTo: string | undefined,
) {
  const accountId = liabilityKey ? liabilityAccountId(liabilityKey) : null;
  const isCreditCard = Boolean(liabilityKey?.startsWith(CREDIT_CARD_KEY_PREFIX));
  return useQuery({
    queryKey: [
      QueryKeys.ACTIVITIES,
      "periodTransactions",
      accountId,
      isCreditCard,
      dateFrom,
      dateTo,
    ],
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
      const transactions = activities
        .map((activity) => toPeriodTransaction(activity, isCreditCard))
        .filter((transaction): transaction is PeriodTransaction => transaction !== null);
      return withComparableChanges(transactions, dateTo ?? formatDateISO(new Date()));
    },
    enabled: Boolean(accountId),
  });
}

/** The largest transactions by size in a common currency, for a short preview. */
export function largestTransactions(
  transactions: PeriodTransaction[],
  limit: number,
): PeriodTransaction[] {
  return [...transactions]
    .sort((a, b) => Math.abs(b.comparableChange) - Math.abs(a.comparableChange))
    .slice(0, limit);
}

export function TransactionRow({ transaction }: { transaction: PeriodTransaction }) {
  const dateFormatting = useDateFormatting();
  const { settings } = useSettingsContext();
  const appTimezone = settings?.timezone?.trim() || undefined;
  const isCharge = transaction.owedChange > 0;
  return (
    <div
      className="flex items-center justify-between gap-3 py-1.5"
      data-testid="period-transaction"
    >
      <div className="min-w-0">
        <p dir="auto" className="text-foreground/90 truncate text-sm rtl:text-right">
          {transaction.description}
        </p>
        <p className="text-muted-foreground text-xs">
          {formatDateTime(transaction.date, dateFormatting, appTimezone).date}
        </p>
      </div>
      <span className={`shrink-0 text-sm tabular-nums ${isCharge ? "text-loss" : "text-gain"}`}>
        {isCharge ? "+" : "−"}
        <PrivacyAmount value={Math.abs(transaction.owedChange)} currency={transaction.currency} />
      </span>
    </div>
  );
}
