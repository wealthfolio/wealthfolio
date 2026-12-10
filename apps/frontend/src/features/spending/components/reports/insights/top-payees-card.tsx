import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

import { AnimatedToggleGroup, PrivacyAmount } from "@wealthfolio/ui";
import { Card } from "@wealthfolio/ui/components/ui/card";

import { cn } from "@/lib/utils";

import { NO_PAYEE_FILTER } from "../../../lib/payee";
import type { ReportsRange } from "../../../lib/reports-period";
import { formatZonedDateKey } from "../../../lib/timezone";
import type { PayeeInsight, TopPayees } from "../../../types/insight";
import type { PayeeSuggestion } from "../../../types/payee";
import { PayeeAvatar } from "../../payee-avatar";
import { PayeeSuggestionsCallout } from "../../payee-suggestions";
import type { PayeeFlow } from "./payee-insight-sheet";

type Flow = PayeeFlow;

interface TopPayeesCardProps {
  spending?: TopPayees;
  income?: TopPayees;
  currency: string;
  /** Carried into the links to the transactions. */
  range: ReportsRange;
  timezone?: string | null;
  /** Payees found in bank texts, offered at the bottom. */
  suggestions?: PayeeSuggestion[];
  /** Opens a payee's insights from its row. Without it, a row opens its transactions. */
  onOpenPayee?: (row: PayeeInsight, flow: Flow) => void;
}

/**
 * The payees of the period's spending or of its income, one at a time: most
 * people have a payee or two for income. Each list adds up to the period's
 * total. Shows nothing until a transaction has a payee or one is suggested.
 */
export function TopPayeesCard({
  spending,
  income,
  currency,
  range,
  timezone,
  suggestions = [],
  onOpenPayee,
}: TopPayeesCardProps) {
  const { t } = useTranslation();
  const [picked, setPicked] = useState<Flow>("spending");
  const sections = [
    { flow: "spending" as const, title: t("spending:cashFlow.spending"), payees: spending },
    { flow: "income" as const, title: t("spending:cashFlow.income"), payees: income },
  ].flatMap((section) =>
    section.payees?.top.length ? [{ ...section, payees: section.payees }] : [],
  );
  if (sections.length === 0 && suggestions.length === 0) return null;
  const shown = sections.find(({ flow }) => flow === picked) ?? sections[0];

  /** The section's own transactions: a payee can have both spending and income. */
  const transactionsLink = (payeeId: string, flow: Flow) => {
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
      <div className="flex min-h-7 items-center justify-between gap-3">
        <h2 className="text-base font-semibold tracking-tight">{t("spending:payees.topTitle")}</h2>
        {sections.length > 1 && shown && (
          <AnimatedToggleGroup<Flow>
            variant="secondary"
            size="xs"
            items={sections.map(({ flow, title }) => ({ value: flow, label: title }))}
            value={shown.flow}
            onValueChange={setPicked}
            aria-label={t("spending:payees.topTitle")}
          />
        )}
      </div>
      {shown && (
        <PayeeList
          {...shown}
          showTitle={sections.length === 1}
          currency={currency}
          transactionsLink={transactionsLink}
          onOpenPayee={onOpenPayee}
        />
      )}
      {/* Until a transaction has a payee, it is all the card has. */}
      <PayeeSuggestionsCallout
        suggestions={suggestions}
        prominent={sections.length === 0}
        className={sections.length > 0 ? "border-border/60 mt-4 border-t pt-4" : "mt-3"}
      />
    </Card>
  );
}

interface PayeeListProps {
  flow: Flow;
  title: string;
  payees: TopPayees;
  /** Without a switch, the list says which direction it is. */
  showTitle: boolean;
  currency: string;
  transactionsLink: (payeeId: string, flow: Flow) => string;
  onOpenPayee?: (row: PayeeInsight, flow: Flow) => void;
}

function PayeeList({
  flow,
  title,
  payees: { top, other, otherPayees, unassigned },
  showTitle,
  currency,
  transactionsLink,
  onOpenPayee,
}: PayeeListProps) {
  const { t } = useTranslation();
  const largest = Math.max(...top.map((row) => row.amount), 0);
  const countLabel = (count: number) => t("spending:payees.transactionCount", { count });
  // Each row stacks every count of the list in one cell and shows its own, so
  // all counts take the widest one's width and the bars end in one line.
  const countLabels = [...new Set(top.map((row) => countLabel(row.count)))];
  return (
    <section aria-label={title} className="mt-4">
      {showTitle && (
        <h3 className="text-muted-foreground/70 text-2xs mb-2 font-semibold tracking-[0.12em] uppercase">
          {title}
        </h3>
      )}
      <ul>
        {top.map((row) => {
          const { payee, amount, count } = row;
          const content = (
            <>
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
                  <span className="bg-foreground/5 h-1.5 min-w-0 flex-1 overflow-hidden rounded-full">
                    <span
                      className={cn(
                        "block h-full rounded-full",
                        flow === "income" ? "bg-success/65" : "bg-chart-1",
                      )}
                      style={{
                        width: `${largest > 0 ? Math.max(0, amount / largest) * 100 : 0}%`,
                      }}
                    />
                  </span>
                  <span className="text-muted-foreground text-2xs grid shrink-0 text-end tabular-nums">
                    {countLabels.map((label) => {
                      const other = label !== countLabel(count);
                      return (
                        <span
                          key={label}
                          aria-hidden={other || undefined}
                          className={cn("col-start-1 row-start-1", other && "invisible")}
                        >
                          {label}
                        </span>
                      );
                    })}
                  </span>
                </span>
              </span>
            </>
          );
          const rowClass =
            "hover:bg-muted/40 -mx-2 flex w-[calc(100%+1rem)] items-center gap-3 rounded-md px-2 py-1.5 text-start transition-colors";
          return (
            <li key={payee.id}>
              {onOpenPayee ? (
                <button type="button" className={rowClass} onClick={() => onOpenPayee(row, flow)}>
                  {content}
                </button>
              ) : (
                <Link to={transactionsLink(payee.id, flow)} className={rowClass}>
                  {content}
                </Link>
              )}
            </li>
          );
        })}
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
}
