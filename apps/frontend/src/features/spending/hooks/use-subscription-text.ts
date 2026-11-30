import { useTranslation } from "react-i18next";

import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { useAmountFormatting, useDateFormatting } from "@wealthfolio/ui";

import type { SubscriptionCadence, SubscriptionView } from "../types/subscription";

/** The texts about a subscription, in the user's formats and privacy mode. */
export function useSubscriptionText() {
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  const { formatAmount } = useAmountFormatting();
  const { formatCalendarDate } = useDateFormatting();

  const money = (amount: number, currency: string) =>
    isBalanceHidden ? "••••" : formatAmount(amount, currency);
  const date = (day: string) =>
    formatCalendarDate(day, { month: "short", day: "numeric", year: "numeric" });
  const CADENCES: Record<SubscriptionCadence, string> = {
    weekly: t("spending:subscriptions.weekly"),
    biweekly: t("spending:subscriptions.biweekly"),
    monthly: t("spending:subscriptions.monthly"),
    quarterly: t("spending:subscriptions.quarterly"),
    yearly: t("spending:subscriptions.yearly"),
  };

  return {
    money,
    date,
    /** How often, and when next or why not. */
    schedule: ({
      cadence,
      nextDate,
      status,
    }: Pick<SubscriptionView, "cadence" | "nextDate"> & {
      status?: SubscriptionView["status"];
    }) =>
      [
        // A newer app can have saved one this app does not know.
        CADENCES[cadence] ?? cadence,
        nextDate && t("spending:subscriptions.next", { date: date(nextDate) }),
        status === "paused" && t("spending:subscriptions.paused"),
        status === "cancelled" && t("spending:subscriptions.cancelled"),
      ]
        .filter(Boolean)
        .join(" · "),
    /** Says what is known: a payment that was not found may have been made. */
    late: ({ late }: Pick<SubscriptionView, "late">) =>
      late &&
      t(late.imported ? "spending:subscriptions.notFound" : "spending:subscriptions.notImported", {
        date: date(late.expectedDate),
      }),
    newAmount: ({ newAmount, currency }: Pick<SubscriptionView, "newAmount" | "currency">) =>
      newAmount !== null &&
      t("spending:subscriptions.newAmount", { amount: money(newAmount, currency) }),
  };
}
