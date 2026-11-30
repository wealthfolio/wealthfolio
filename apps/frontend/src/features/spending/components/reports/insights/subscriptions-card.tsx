import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";

import { Button, Icons } from "@wealthfolio/ui";
import { Card } from "@wealthfolio/ui/components/ui/card";

import { useSubscriptionText } from "../../../hooks/use-subscription-text";
import { useSubscriptionMutations, useSubscriptions } from "../../../hooks/use-subscriptions";
import type {
  SubscriptionProposal,
  SubscriptionTotals,
  SubscriptionView,
} from "../../../types/subscription";
import { PayeeAvatar } from "../../payee-avatar";
import { SubscriptionSheet } from "../../subscription-sheet";

/** Rows of a list shown before the rest are asked for. */
const SHOWN = 5;

/**
 * Payments that repeat: what the active ones come to and expect next, and
 * those found that wait for a decision. Dismissed ones are kept at the end, to
 * confirm one after all. It is about now, not the period.
 * Shows nothing until there is one.
 */
export function SubscriptionsCard() {
  const { t } = useTranslation();
  const { data, isError, refetch } = useSubscriptions();
  const [openId, setOpenId] = useState<string>();
  const open = data?.subscriptions.find((subscription) => subscription.id === openId);

  if (!data) {
    if (!isError) return null;
    return (
      <Card className="flex items-center justify-between gap-3 p-5 text-sm">
        {t("spending:subscriptions.loadError")}
        <Button variant="outline" size="sm" onClick={() => refetch()}>
          {t("common:retry")}
        </Button>
      </Card>
    );
  }
  const { subscriptions, dismissed, proposals, totals, currency } = data;
  if (subscriptions.length + dismissed.length + proposals.length === 0) return null;
  const active = subscriptions.filter(({ status }) => status === "active");
  const inactive = subscriptions.filter(({ status }) => status !== "active");

  const row = (subscription: SubscriptionView) => (
    <SubscriptionRow
      key={subscription.id}
      subscription={subscription}
      onOpen={() => setOpenId(subscription.id)}
    />
  );
  return (
    <Card className="space-y-5 p-5">
      <h2 className="text-base font-semibold tracking-tight">
        {t("spending:subscriptions.title")}
      </h2>
      {totals.length > 0 && (
        <dl className="grid gap-4 sm:grid-cols-2">
          {totals.map((total) => (
            <Total key={total.direction} total={total} currency={currency} />
          ))}
        </dl>
      )}
      {proposals.length > 0 && (
        <section aria-labelledby="subscription-proposals">
          <h3 id="subscription-proposals" className="text-sm font-medium">
            {t("spending:subscriptions.proposals")}
          </h3>
          <Rows>
            {proposals.map((proposal) => (
              <ProposalRow key={keyOf(proposal)} proposal={proposal} />
            ))}
          </Rows>
        </section>
      )}
      {active.length > 0 && <Rows>{active.map(row)}</Rows>}
      {inactive.length > 0 && (
        <Collapsed title={t("spending:subscriptions.inactive", { count: inactive.length })}>
          {inactive.map(row)}
        </Collapsed>
      )}
      {dismissed.length > 0 && (
        <Collapsed title={t("spending:subscriptions.dismissed", { count: dismissed.length })}>
          {dismissed.map((subscription) => (
            <DismissedRow key={subscription.id} subscription={subscription} />
          ))}
        </Collapsed>
      )}
      {open && (
        <SubscriptionSheet key={open.id} subscription={open} onClose={() => setOpenId(undefined)} />
      )}
    </Card>
  );
}

const keyOf = (proposal: SubscriptionProposal) =>
  [proposal.payee.id, proposal.direction, proposal.currency, proposal.payments[0]?.activityId].join(
    ":",
  );

function Rows({ children }: { children: ReactNode[] }) {
  const { t } = useTranslation();
  const [all, setAll] = useState(false);
  return (
    <>
      <ul className="divide-border/60 divide-y">{all ? children : children.slice(0, SHOWN)}</ul>
      {!all && children.length > SHOWN && (
        <Button variant="ghost" size="sm" className="-ms-2" onClick={() => setAll(true)}>
          {t("spending:payees.showMore")}
        </Button>
      )}
    </>
  );
}

function Collapsed({ title, children }: { title: string; children: ReactNode[] }) {
  return (
    <details>
      <summary className="text-muted-foreground hover:text-foreground cursor-pointer text-xs font-medium">
        {title}
      </summary>
      <Rows>{children}</Rows>
    </details>
  );
}

function Total({ total, currency }: { total: SubscriptionTotals; currency: string }) {
  const { t } = useTranslation();
  const { money } = useSubscriptionText();
  const perMonth = (amount: number, code: string) =>
    t("spending:subscriptions.perMonth", { amount: money(amount, code) });
  return (
    <div>
      <dt className="text-muted-foreground text-xs">
        {t(
          total.direction === "outflow" ? "spending:cashFlow.spending" : "spending:cashFlow.income",
        )}
      </dt>
      {total.monthly !== null && total.yearly !== null ? (
        <dd className="tabular-nums">
          <span className="block text-lg font-semibold">{perMonth(total.monthly, currency)}</span>
          <span className="text-muted-foreground block text-xs">
            {t("spending:subscriptions.perYear", { amount: money(total.yearly, currency) })}
          </span>
        </dd>
      ) : (
        <dd className="tabular-nums">
          {total.byCurrency.map((rate) => (
            <span key={rate.currency} className="block text-sm font-semibold">
              {perMonth(rate.monthly, rate.currency)}
            </span>
          ))}
          <span className="text-muted-foreground block text-xs">
            {t("spending:subscriptions.withoutRate", {
              count: total.withoutRate,
              total: total.count,
            })}
          </span>
        </dd>
      )}
    </div>
  );
}

function ProposalRow({ proposal }: { proposal: SubscriptionProposal }) {
  const { t } = useTranslation();
  const { date } = useSubscriptionText();
  const { decide } = useSubscriptionMutations();
  const { payee, payments, direction, currency, cadence, anchorDate, expectedAmount } = proposal;
  const save = (status: "active" | "dismissed") =>
    decide.mutate({
      payeeId: payee.id,
      direction,
      currency,
      cadence,
      anchorDate,
      expectedAmount,
      status,
    });
  const last = payments[payments.length - 1];
  return (
    <DecisionRow
      series={proposal}
      note={
        last && t("spending:subscriptions.found", { count: payments.length, date: date(last.date) })
      }
      pending={decide.isPending}
      onConfirm={() => save("active")}
      onDismiss={() => save("dismissed")}
    />
  );
}

function DismissedRow({ subscription }: { subscription: SubscriptionView }) {
  const { t } = useTranslation();
  const { money, date } = useSubscriptionText();
  const { update } = useSubscriptionMutations();
  const { id, currency, lastPayment } = subscription;
  return (
    <DecisionRow
      series={subscription}
      note={
        lastPayment &&
        t("spending:subscriptions.lastPayment", {
          amount: money(lastPayment.amount, currency),
          date: date(lastPayment.date),
        })
      }
      pending={update.isPending}
      onConfirm={() => update.mutate({ id, patch: { status: "active" } })}
    />
  );
}

interface DecisionRowProps {
  series: SubscriptionProposal | SubscriptionView;
  note?: string | null;
  pending: boolean;
  onConfirm: () => void;
  onDismiss?: () => void;
}

/** A series that is not a subscription, or not yet. */
function DecisionRow({ series, note, pending, onConfirm, onDismiss }: DecisionRowProps) {
  const { t } = useTranslation();
  const text = useSubscriptionText();
  const { payee } = series;
  return (
    <li className="flex flex-wrap items-center gap-x-3 gap-y-2 py-2.5">
      <PayeeAvatar payee={payee} className="size-8" />
      <div className="min-w-40 flex-1">
        <p className="flex items-baseline justify-between gap-3 text-sm">
          <span dir="auto" className="min-w-0 truncate font-medium">
            {payee.name}
          </span>
          <Amount {...series} />
        </p>
        <p className="text-muted-foreground text-xs">{text.schedule(series)}</p>
        {note && <p className="text-muted-foreground text-xs">{note}</p>}
      </div>
      <div className="ms-auto flex gap-2">
        {onDismiss && (
          <Button
            variant="ghost"
            size="sm"
            disabled={pending}
            aria-label={t("spending:subscriptions.dismissNamed", { name: payee.name })}
            onClick={onDismiss}
          >
            {t("spending:subscriptions.dismiss")}
          </Button>
        )}
        <Button
          variant="outline"
          size="sm"
          disabled={pending}
          aria-label={t("spending:subscriptions.confirmNamed", { name: payee.name })}
          onClick={onConfirm}
        >
          {t("spending:subscriptions.confirm")}
        </Button>
      </div>
    </li>
  );
}

function SubscriptionRow({
  subscription,
  onOpen,
}: {
  subscription: SubscriptionView;
  onOpen: () => void;
}) {
  const { t } = useTranslation();
  const text = useSubscriptionText();
  const { payee, duplicateIds } = subscription;
  const notes = [
    text.late(subscription),
    text.newAmount(subscription),
    duplicateIds.length > 0 && t("spending:subscriptions.duplicates"),
  ].filter(Boolean);
  return (
    <li>
      <button
        type="button"
        onClick={onOpen}
        className="hover:bg-muted/40 -mx-2 flex w-[calc(100%+1rem)] items-center gap-3 rounded-md px-2 py-2.5 text-start transition-colors"
      >
        <PayeeAvatar payee={payee} className="size-8" />
        <span className="min-w-0 flex-1">
          <span className="flex items-baseline justify-between gap-3 text-sm">
            <span dir="auto" className="min-w-0 truncate font-medium">
              {payee.name}
            </span>
            <Amount {...subscription} />
          </span>
          <span className="text-muted-foreground block text-xs">{text.schedule(subscription)}</span>
          {notes.map((note) => (
            <span key={String(note)} className="text-foreground block text-xs">
              {note}
            </span>
          ))}
        </span>
        <Icons.ChevronRight
          className="text-muted-foreground/50 h-4 w-4 shrink-0 rtl:rotate-180"
          aria-hidden="true"
        />
      </button>
    </li>
  );
}

/** Income has a sign, as both kinds are in one list. */
function Amount({
  direction,
  expectedAmount,
  currency,
}: Pick<SubscriptionProposal, "direction" | "expectedAmount" | "currency">) {
  const { money } = useSubscriptionText();
  const isIncome = direction === "inflow";
  return (
    <span className={isIncome ? "text-success shrink-0 tabular-nums" : "shrink-0 tabular-nums"}>
      {isIncome && "+"}
      {money(expectedAmount, currency)}
    </span>
  );
}
