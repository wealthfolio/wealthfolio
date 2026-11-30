import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

import { PrivacyAmount } from "@wealthfolio/ui";
import { Card } from "@wealthfolio/ui/components/ui/card";

import { NO_PAYEE_FILTER } from "../../../lib/payee";
import type { ReportsRange } from "../../../lib/reports-period";
import { formatZonedDateKey } from "../../../lib/timezone";
import type { TopPayees } from "../../../types/insight";
import { PayeeAvatar } from "../../payee-avatar";

interface TopPayeesCardProps {
  spending?: TopPayees;
  income?: TopPayees;
  currency: string;
  /** Carried into the links to the transactions. */
  range: ReportsRange;
  timezone?: string | null;
}

/**
 * The payees of the period's spending and of its income. Each list adds up to
 * the period's total. Shows nothing until a transaction has a payee.
 */
export function TopPayeesCard({ spending, income, currency, range, timezone }: TopPayeesCardProps) {
  const { t } = useTranslation();
  const sections = [
    { flow: "spending", title: t("spending:cashFlow.spending"), payees: spending },
    { flow: "income", title: t("spending:cashFlow.income"), payees: income },
  ].flatMap((section) =>
    section.payees?.top.length ? [{ ...section, payees: section.payees }] : [],
  );
  if (sections.length === 0) return null;

  /** The section's own transactions: a payee can have both spending and income. */
  const transactionsLink = (payeeId: string, flow: string) => {
    const params = new URLSearchParams({
      tab: "spending",
      payees: payeeId,
      flows: flow,
      from: formatZonedDateKey(range.start, timezone),
      to: formatZonedDateKey(range.end, timezone),
    });
    return `/activities?${params.toString()}`;
  };

  return (
    <Card className="p-5">
      <h2 className="text-base font-semibold tracking-tight">{t("spending:payees.topTitle")}</h2>
      <div className={sections.length > 1 ? "mt-4 grid gap-6 md:grid-cols-2" : "mt-4"}>
        {sections.map(({ flow, title, payees: { top, other, otherPayees, unassigned } }) => {
          const largest = Math.max(...top.map((row) => row.amount), 0);
          return (
            <section key={title} aria-label={title}>
              <h3 className="text-muted-foreground/70 text-2xs font-semibold tracking-[0.12em] uppercase">
                {title}
              </h3>
              <ul className="mt-2">
                {top.map(({ payee, amount, count }) => (
                  <li key={payee.id}>
                    <Link
                      to={transactionsLink(payee.id, flow)}
                      className="hover:bg-muted/40 -mx-2 flex items-center gap-3 rounded-md px-2 py-1.5 transition-colors"
                    >
                      <PayeeAvatar payee={payee} className="size-8" />
                      <span className="min-w-0 flex-1">
                        <span className="flex items-baseline justify-between gap-3 text-sm">
                          <span dir="auto" className="min-w-0 truncate font-medium">
                            {payee.name}
                          </span>
                          <PrivacyAmount
                            value={amount}
                            currency={currency}
                            className="shrink-0 font-medium tabular-nums"
                          />
                        </span>
                        <span className="mt-1 flex items-center gap-3">
                          {/* A payee with more refunds than spending has no bar. */}
                          <span className="bg-muted h-1 min-w-0 flex-1 overflow-hidden rounded-full">
                            <span
                              className="bg-primary/60 block h-full rounded-full"
                              style={{
                                width: `${largest > 0 ? Math.max(0, amount / largest) * 100 : 0}%`,
                              }}
                            />
                          </span>
                          <span className="text-muted-foreground text-2xs shrink-0 tabular-nums">
                            {t("spending:payees.transactionCount", { count })}
                          </span>
                        </span>
                      </span>
                    </Link>
                  </li>
                ))}
              </ul>
              <div className="text-muted-foreground mt-2 space-y-1 text-xs tabular-nums">
                {otherPayees > 0 && (
                  <p className="flex justify-between gap-3">
                    {t("spending:payees.otherPayees", { count: otherPayees })}
                    <PrivacyAmount value={other.amount} currency={currency} />
                  </p>
                )}
                {unassigned.count > 0 && (
                  <Link
                    to={transactionsLink(NO_PAYEE_FILTER, flow)}
                    className="hover:text-foreground flex justify-between gap-3 underline-offset-4 hover:underline"
                  >
                    {t("spending:payees.clear")}
                    <PrivacyAmount value={unassigned.amount} currency={currency} />
                  </Link>
                )}
              </div>
            </section>
          );
        })}
      </div>
    </Card>
  );
}
