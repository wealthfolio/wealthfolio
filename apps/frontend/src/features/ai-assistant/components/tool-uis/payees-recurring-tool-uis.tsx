import { PayeeAvatar } from "@/features/spending/components/payee-avatar";
import { usePayeeIndex } from "@/features/spending/hooks/use-payees";
import { useSubscriptionText } from "@/features/spending/hooks/use-subscription-text";
import type { SubscriptionStatus } from "@/features/spending/types/subscription";
import type { ToolCallMessagePartProps } from "@assistant-ui/react";
import { makeAssistantToolUI } from "@assistant-ui/react";
import { Badge, useDateFormatting } from "@wealthfolio/ui";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { memo } from "react";
import { useTranslation } from "react-i18next";
import {
  SpendingCard,
  SpendingCardSkeleton,
  SpendingUnavailable,
  useSpendingAmount,
} from "./spending-card-shared";
import { unwrapSpendingResult } from "./spending-result-utils";
import type {
  GetRecurringPaymentsOutput,
  ListPayeesOutput,
  RecurringPaymentRow,
  RecurringProposalRow,
} from "./spending-tool-types";

type ToolArgs = Record<string, unknown>;

/**
 * A payee's avatar as the Payees page shows it: the tools send an ID and a
 * name, and the app's own payee list adds the logo, icon and colour.
 */
export function ChatPayeeAvatar({
  payee,
  className,
}: {
  payee: { id: string; name: string };
  className?: string;
}) {
  const known = usePayeeIndex()?.get(payee.id);
  // The payee's current look, under the name the change shows.
  return (
    <PayeeAvatar
      payee={known ? { ...known, name: payee.name } : { name: payee.name }}
      className={className}
    />
  );
}

const cardIcon = "text-muted-foreground h-4 w-4 shrink-0";

// ============================================================================
// list_payees: payees with their all-time usage
// ============================================================================

export function ListPayeesContentImpl({
  result,
  status,
}: ToolCallMessagePartProps<ToolArgs, ListPayeesOutput>) {
  const { t } = useTranslation();
  const dates = useDateFormatting();
  const amount = useSpendingAmount();
  const data = unwrapSpendingResult<ListPayeesOutput>(result);

  const title = t("ai:spendingCards.payeesTitle");
  if (status?.type === "running") return <SpendingCardSkeleton title={title} />;
  if (!data) return null;
  if (data.context && data.context.availability !== "available") {
    return <SpendingUnavailable availability={data.context.availability} />;
  }

  const payees = data.payees ?? [];
  const most = Math.max(0, ...payees.map((payee) => payee.spent));
  return (
    <SpendingCard
      title={title}
      icon={<Icons.Store className={cardIcon} />}
      subtitle={t("ai:spendingCards.allTime", { currency: data.currency })}
      badge={
        <Badge variant="secondary" className="shrink-0">
          {t("ai:spendingCards.payeesCount", { count: data.totalCount ?? payees.length })}
        </Badge>
      }
    >
      {payees.length === 0 ? (
        <p className="text-muted-foreground py-2 text-xs">{t("ai:spendingCards.noPayees")}</p>
      ) : (
        <ul className="divide-border/60 max-h-80 divide-y overflow-y-auto">
          {payees.map((payee) => (
            <li key={payee.id} className="flex items-center gap-3 py-2">
              <ChatPayeeAvatar payee={payee} className="size-8" />
              <div className="min-w-0 flex-1">
                <p dir="auto" className="truncate text-sm rtl:text-right">
                  {payee.name}
                </p>
                {most > 0 ? (
                  <div className="bg-muted mt-1.5 h-1 overflow-hidden rounded-full">
                    <div
                      className="bg-primary/40 h-full rounded-full"
                      style={{ width: `${(Math.max(payee.spent, 0) / most) * 100}%` }}
                    />
                  </div>
                ) : null}
              </div>
              <div className="shrink-0 text-end">
                {/* What was spent there, or for a payer only what came in. */}
                {payee.spent === 0 && payee.income > 0 ? (
                  <p className="text-success text-sm font-medium tabular-nums">
                    +{amount(payee.income, data.currency)}
                    {payee.missingRates ? "*" : ""}
                  </p>
                ) : (
                  <p className="text-sm font-medium tabular-nums">
                    {amount(payee.spent, data.currency)}
                    {payee.missingRates ? "*" : ""}
                  </p>
                )}
                <p className="text-muted-foreground text-xs tabular-nums">
                  {[
                    t("ai:spendingCards.transactionsCount", { count: payee.transactionCount }),
                    payee.lastDate
                      ? dates.formatDate(payee.lastDate, { month: "short", day: "numeric" })
                      : null,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </p>
              </div>
            </li>
          ))}
        </ul>
      )}
      {payees.some((payee) => payee.missingRates) ? (
        <p className="text-muted-foreground mt-2 text-xs">
          {t("ai:spendingCards.missingRatesNote")}
        </p>
      ) : null}
      {data.hasMore ? (
        <p className="text-muted-foreground mt-2 text-xs">
          {t("ai:spendingCards.showing", { shown: payees.length, total: data.totalCount })}
        </p>
      ) : null}
    </SpendingCard>
  );
}

// ============================================================================
// get_recurring_payments: saved recurring payments and proposals
// ============================================================================

const STATUS_BADGES: Record<SubscriptionStatus, "success-subtle" | "warning-subtle" | "secondary"> =
  {
    active: "success-subtle",
    paused: "warning-subtle",
    cancelled: "secondary",
    dismissed: "secondary",
  };

function RecurringRow({
  row,
  status,
}: {
  row: RecurringPaymentRow | RecurringProposalRow;
  status?: { value: SubscriptionStatus; label: string };
}) {
  const text = useSubscriptionText();
  return (
    <li className="flex items-center gap-3 py-2">
      <ChatPayeeAvatar payee={row.payee} className="size-8" />
      <div className="min-w-0 flex-1">
        <p className="flex min-w-0 items-center gap-2 text-sm">
          <span dir="auto" className="truncate">
            {row.payee.name}
          </span>
          {status && status.value !== "active" ? (
            <Badge variant={STATUS_BADGES[status.value]} className="shrink-0">
              {status.label}
            </Badge>
          ) : null}
        </p>
        <p className="text-muted-foreground truncate text-xs">
          {text.schedule({ cadence: row.cadence, nextDate: row.nextDate }, { short: true })}
        </p>
      </div>
      <span
        className={
          row.direction === "inflow"
            ? "text-success shrink-0 text-sm font-medium whitespace-nowrap tabular-nums"
            : "shrink-0 text-sm font-medium whitespace-nowrap tabular-nums"
        }
      >
        {row.direction === "inflow" ? "+" : ""}
        {/* As the Recurring page and its totals: the new price once seen. */}
        {text.money(("newAmount" in row && row.newAmount) || row.expectedAmount, row.currency)}
      </span>
    </li>
  );
}

export function RecurringPaymentsContentImpl({
  result,
  status,
}: ToolCallMessagePartProps<ToolArgs, GetRecurringPaymentsOutput>) {
  const { t } = useTranslation();
  const amount = useSpendingAmount();
  const data = unwrapSpendingResult<GetRecurringPaymentsOutput>(result);

  const title = t("ai:spendingCards.recurringTitle");
  if (status?.type === "running") return <SpendingCardSkeleton title={title} />;
  if (!data) return null;
  if (data.context && data.context.availability !== "available") {
    return <SpendingUnavailable availability={data.context.availability} />;
  }

  const statuses: Record<SubscriptionStatus, string> = {
    active: t("ai:spendingReview.statusActive"),
    paused: t("ai:spendingReview.statusPaused"),
    cancelled: t("ai:spendingReview.statusCancelled"),
    dismissed: t("ai:spendingReview.statusDismissed"),
  };
  const subscriptions = data.subscriptions ?? [];
  const proposals = data.proposals ?? [];
  const totals = (data.totals ?? []).filter(
    (total) => total.monthly !== null || total.byCurrency.length > 0,
  );

  return (
    <SpendingCard
      title={title}
      icon={<Icons.Repeat className={cardIcon} />}
      subtitle={t(
        // A total with no exchange rate is shown in its own currencies.
        totals.some((total) => total.monthly === null)
          ? "ai:spendingCards.recurringSubtitleByCurrency"
          : "ai:spendingCards.recurringSubtitle",
      )}
    >
      {subscriptions.length === 0 && proposals.length === 0 ? (
        <p className="text-muted-foreground py-2 text-xs">{t("ai:spendingCards.noRecurring")}</p>
      ) : (
        <div className="space-y-3">
          {totals.length > 0 ? (
            <div className="grid grid-cols-2 gap-2">
              {totals.map((total) => (
                <div key={total.direction} className="bg-muted/60 rounded-md px-3 py-2">
                  <div className="text-muted-foreground text-xs">
                    {total.direction === "inflow"
                      ? t("ai:spendingCards.income")
                      : t("ai:spendingCards.spending")}
                  </div>
                  <div
                    className={
                      total.direction === "inflow"
                        ? "text-success text-base font-medium tabular-nums"
                        : "text-base font-medium tabular-nums"
                    }
                  >
                    {t("ai:spendingCards.perMonth", {
                      // Without a rate there is no base total: each currency's.
                      amount:
                        total.monthly !== null
                          ? amount(total.monthly, data.currency)
                          : total.byCurrency
                              .map((part) => amount(part.monthly, part.currency))
                              .join(" + "),
                    })}
                  </div>
                </div>
              ))}
            </div>
          ) : null}
          <div className="max-h-96 space-y-3 overflow-y-auto">
            {subscriptions.length > 0 ? (
              <ul className="divide-border/60 divide-y">
                {subscriptions.map((row) => (
                  <RecurringRow
                    key={row.id}
                    row={row}
                    status={{ value: row.status, label: statuses[row.status] ?? row.status }}
                  />
                ))}
              </ul>
            ) : null}
            {proposals.length > 0 ? (
              <div className="rounded-md border border-dashed px-3 py-1">
                <p className="text-muted-foreground pt-2 text-xs">
                  {t("ai:spendingCards.proposalsTitle")}
                </p>
                <ul className="divide-border/60 divide-y">
                  {proposals.map((row) => (
                    <RecurringRow
                      key={`${row.payee.id}-${row.direction}-${row.currency}-${row.anchorDate}-${row.expectedAmount}`}
                      row={row}
                    />
                  ))}
                </ul>
              </div>
            ) : null}
          </div>
        </div>
      )}
    </SpendingCard>
  );
}

const ListPayeesContent = memo(ListPayeesContentImpl);
const RecurringPaymentsContent = memo(RecurringPaymentsContentImpl);

export const ListPayeesToolUI = makeAssistantToolUI<ToolArgs, ListPayeesOutput>({
  toolName: "list_payees",
  render: (props) => <ListPayeesContent {...props} />,
});

export const RecurringPaymentsToolUI = makeAssistantToolUI<ToolArgs, GetRecurringPaymentsOutput>({
  toolName: "get_recurring_payments",
  render: (props) => <RecurringPaymentsContent {...props} />,
});
