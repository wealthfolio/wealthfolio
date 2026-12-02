import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";

import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@wealthfolio/ui";
import { Card } from "@wealthfolio/ui/components/ui/card";

import { cn } from "@/lib/utils";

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
 * Payments that repeat: what the active ones come to and expect next. Those
 * found that wait for a decision are reviewed apart, and dismissed ones are
 * kept at the end, to confirm one after all. It is about now, not the period.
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
    <Card className="space-y-4 p-5">
      <h2 className="text-base font-semibold tracking-tight">
        {t("spending:subscriptions.title")}
      </h2>
      {totals.map((total) => (
        <Total key={total.direction} total={total} currency={currency} />
      ))}
      {active.length > 0 && <Rows>{active.map(row)}</Rows>}
      {proposals.length > 0 && <FoundPayments proposals={proposals} />}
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

/** One line that the found payments wait, and the review of them. */
function FoundPayments({ proposals }: { proposals: SubscriptionProposal[] }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  return (
    <div className="bg-muted/40 flex items-center justify-between gap-3 rounded-md px-3 py-2">
      <p className="text-muted-foreground min-w-0 text-sm">
        {t("spending:subscriptions.foundCount", { count: proposals.length })}
      </p>
      <Button variant="outline" size="sm" className="shrink-0" onClick={() => setOpen(true)}>
        {t("spending:subscriptions.review")}
      </Button>
      <Dialog open={open && proposals.length > 0} onOpenChange={setOpen}>
        <DialogContent className="flex max-h-[90dvh] flex-col sm:max-w-xl">
          <DialogHeader>
            <DialogTitle>{t("spending:subscriptions.proposals")}</DialogTitle>
            <DialogDescription>{t("spending:subscriptions.foundDescription")}</DialogDescription>
          </DialogHeader>
          <div className="min-h-0 overflow-y-auto">
            <Rows>
              {proposals.map((proposal) => (
                <ProposalRow key={keyOf(proposal)} proposal={proposal} />
              ))}
            </Rows>
          </div>
        </DialogContent>
      </Dialog>
    </div>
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

/**
 * What a direction's active subscriptions come to a month, and what this
 * month still expects. The bar shows once something was paid.
 */
function Total({ total, currency }: { total: SubscriptionTotals; currency: string }) {
  const { t } = useTranslation();
  const { money } = useSubscriptionText();
  const outflow = total.direction === "outflow";
  const label = (key: string) => <p className="text-muted-foreground text-xs">{t(key)}</p>;
  return (
    <div className="flex flex-wrap items-end justify-between gap-x-6 gap-y-3">
      <div className="tabular-nums">
        {label(
          outflow
            ? "spending:subscriptions.monthlySpending"
            : "spending:subscriptions.monthlyIncome",
        )}
        {total.monthly !== null && total.yearly !== null ? (
          <>
            <p className="text-2xl font-semibold tracking-tight">
              {money(total.monthly, currency)}
            </p>
            <p className="text-muted-foreground text-xs">
              {t("spending:subscriptions.perYear", { amount: money(total.yearly, currency) })}
            </p>
          </>
        ) : (
          <>
            {total.byCurrency.map((rate) => (
              <p key={rate.currency} className="text-lg font-semibold">
                {money(rate.monthly, rate.currency)}
              </p>
            ))}
            <p className="text-muted-foreground text-xs">
              {t("spending:subscriptions.withoutRate", {
                count: total.withoutRate,
                total: total.count,
              })}
            </p>
          </>
        )}
      </div>
      {total.thisMonth && (total.thisMonth.left > 0 || total.thisMonth.paid > 0) && (
        <div className="min-w-36 text-end tabular-nums">
          {label(
            outflow
              ? "spending:subscriptions.leftThisMonth"
              : "spending:subscriptions.toComeThisMonth",
          )}
          <p className="font-semibold">{money(total.thisMonth.left, currency)}</p>
          {total.thisMonth.paid > 0 && (
            <>
              <span className="bg-muted mt-1.5 block h-1 overflow-hidden rounded-full">
                <span
                  className="bg-chart-1 block h-full rounded-full"
                  style={{
                    width: `${(total.thisMonth.paid / (total.thisMonth.paid + total.thisMonth.left)) * 100}%`,
                  }}
                />
              </span>
              <p className="text-muted-foreground mt-1 text-xs">
                {t(
                  outflow
                    ? "spending:subscriptions.paidSoFar"
                    : "spending:subscriptions.receivedSoFar",
                  { amount: money(total.thisMonth.paid, currency) },
                )}
              </p>
            </>
          )}
        </div>
      )}
    </div>
  );
}

function ProposalRow({ proposal }: { proposal: SubscriptionProposal }) {
  const { t } = useTranslation();
  const { shortDate } = useSubscriptionText();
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
        last &&
        t("spending:subscriptions.found", { count: payments.length, date: shortDate(last.date) })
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
    <li className="flex items-start gap-3 py-3">
      <PayeeAvatar payee={payee} className="mt-0.5 size-8" />
      <div className="min-w-0 flex-1">
        <p className="flex items-baseline justify-between gap-3 text-sm">
          <span dir="auto" className="min-w-0 truncate font-medium">
            {payee.name}
          </span>
          <Amount {...series} />
        </p>
        <div className="mt-0.5 flex flex-wrap items-end justify-between gap-x-4 gap-y-2">
          <div className="text-muted-foreground min-w-0 text-xs">
            <p>{text.schedule(series, { short: true })}</p>
            {note && <p>{note}</p>}
          </div>
          <div className="ms-auto flex shrink-0 gap-1.5">
            {onDismiss && (
              <Button
                variant="ghost"
                size="sm"
                className="h-8"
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
              className="h-8"
              disabled={pending}
              aria-label={t("spending:subscriptions.confirmNamed", { name: payee.name })}
              onClick={onConfirm}
            >
              {t("spending:subscriptions.confirm")}
            </Button>
          </div>
        </div>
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
  const text = useSubscriptionText();
  const { payee } = subscription;
  const note = text.rowNote(subscription);
  return (
    <li>
      <button
        type="button"
        onClick={onOpen}
        className="hover:bg-muted/40 -mx-2 flex w-[calc(100%+1rem)] items-center gap-3 rounded-md px-2 py-2 text-start transition-colors"
      >
        <PayeeAvatar payee={payee} className="size-8" />
        <span className="min-w-0 flex-1">
          <span dir="auto" className="block truncate text-sm font-medium">
            {payee.name}
          </span>
          <span
            className={cn(
              "block truncate text-xs",
              note ? "text-warning" : "text-muted-foreground",
            )}
          >
            {note ?? text.schedule(subscription, { short: true })}
          </span>
        </span>
        <Amount {...subscription} />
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
    <span
      className={cn("shrink-0 text-sm tabular-nums", isIncome ? "text-success" : "font-medium")}
    >
      {isIncome && "+"}
      {money(expectedAmount, currency)}
    </span>
  );
}
