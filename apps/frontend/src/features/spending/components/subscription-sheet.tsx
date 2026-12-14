import { useEffect, useId, useRef, useState } from "react";
import { subYears } from "date-fns";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

import {
  Button,
  DatePickerInput,
  Icons,
  Label,
  MoneyInput,
  Sheet,
  SheetContent,
  SheetHeader,
  SheetTitle,
  useDateFormatting,
} from "@wealthfolio/ui";

import { cn, formatDateISO, parseLocalDate } from "@/lib/utils";

import { usePayeeUsage } from "../hooks/use-payees";
import { useSubscriptionMutations, useSubscriptions } from "../hooks/use-subscriptions";
import { useSubscriptionText } from "../hooks/use-subscription-text";
import {
  MAX_EXPECTED_AMOUNT,
  type SeriesPayment,
  type SubscriptionView,
  type UpdateSubscription,
} from "../types/subscription";
import { CadencePicker, VariesSwitch } from "./make-recurring";
import { PayeeAvatar } from "./payee-avatar";

/** Months shown in a subscription's history. */
const HISTORY_MONTHS = 12;
/** Price changes listed, the latest last. */
const PRICE_CHANGES = 3;
/** Matched payments listed before the rest are asked for. */
const PAYMENTS_SHOWN = 6;

/** Moves keyboard focus into a form when it opens. */
function useFocusOnOpen(open: boolean) {
  const ref = useRef<HTMLFormElement>(null);
  useEffect(() => {
    if (!open) return;
    // Its chosen option, else its first field.
    const find = (selector: string) => ref.current?.querySelector<HTMLElement>(selector);
    (find('[role="radio"][aria-checked="true"]') ?? find("input:not([disabled])"))?.focus();
  }, [open]);
  return ref;
}

interface SubscriptionSheetProps {
  subscription: SubscriptionView;
  onClose: () => void;
}

/**
 * What a saved subscription costs a year, what it paid lately and what it
 * expects next, and what can be changed about it.
 */
/**
 * The sheet for a recurring payment that the caller read once, as on a
 * transaction: it follows the saved list, so a change that leaves the sheet
 * open shows in it.
 */
export function SavedSubscriptionSheet({ subscription, onClose }: SubscriptionSheetProps) {
  const { data } = useSubscriptions();
  const saved = data?.subscriptions.find(({ id }) => id === subscription.id) ?? subscription;
  return <SubscriptionSheet subscription={saved} onClose={onClose} />;
}

export function SubscriptionSheet({ subscription, onClose }: SubscriptionSheetProps) {
  const { t } = useTranslation();
  const text = useSubscriptionText();
  const { update, merge } = useSubscriptionMutations();
  const { data: usage } = usePayeeUsage();
  const pending = update.isPending || merge.isPending;
  const { payee, currency, status, direction, expectedAmount, yearlyAmount, nextDate, newAmount } =
    subscription;
  const history = useHistory(subscription.payments);
  const transactions = usage?.get(payee.id)?.transactionCount;

  const named = { name: payee.name };
  /** Saves, closes, and says so with a way to undo it. */
  const save = async (
    patch: UpdateSubscription,
    message = t("spending:subscriptions.savedToast", named),
  ) => {
    // What the changed fields are now, which Undo saves again.
    const before: UpdateSubscription = Object.fromEntries(
      Object.keys(patch).map((key) => [key, subscription[key as keyof UpdateSubscription]]),
    );
    try {
      await update.mutateAsync({
        id: subscription.id,
        patch,
        undo: { message, patch: before },
      });
      onClose();
    } catch {
      // The mutation reports the error; the sheet stays open to try again.
    }
  };
  const mergeDuplicates = async () => {
    try {
      await merge.mutateAsync(subscription.id);
      onClose();
    } catch {
      // As above.
    }
  };

  const note = "text-muted-foreground text-sm";
  const late = subscription.late;
  const outflow = direction === "outflow";
  return (
    <Sheet open onOpenChange={(open) => !open && !pending && onClose()}>
      <SheetContent className="flex w-full flex-col gap-0 overflow-hidden p-0 sm:max-w-lg">
        <SheetHeader className="border-b px-6 py-5">
          <div className="flex min-w-0 items-center gap-3 pe-8">
            <PayeeAvatar payee={payee} className="size-10" />
            <div className="min-w-0">
              <SheetTitle className="truncate" dir="auto">
                {payee.name}
              </SheetTitle>
              <p className="text-muted-foreground text-xs">
                {text.schedule({ cadence: subscription.cadence, nextDate: null, status })}
              </p>
            </div>
          </div>
        </SheetHeader>

        <div className="min-h-0 flex-1 space-y-6 overflow-y-auto px-6 py-5">
          <section>
            <p className="text-muted-foreground text-xs">
              {t(
                outflow
                  ? "spending:subscriptions.yearlyCostLabel"
                  : "spending:subscriptions.yearlyIncomeLabel",
              )}
            </p>
            <p className="text-3xl font-semibold tracking-tight tabular-nums">
              {text.money(yearlyAmount, currency)}
            </p>
            <p className="text-muted-foreground text-sm tabular-nums">
              {/* The amount of the next payment, as every list shows it. */}
              {text.money(newAmount ?? expectedAmount, currency)} ·{" "}
              {text.schedule({ cadence: subscription.cadence, nextDate: null })}
            </p>
          </section>

          <section className="grid grid-cols-2 gap-2">
            <Figure
              label={t(
                outflow
                  ? "spending:subscriptions.paidLastYear"
                  : "spending:subscriptions.receivedLastYear",
              )}
              value={text.money(history.total, currency)}
              detail={t("spending:subscriptions.payments", { count: history.count })}
            />
            {nextDate ? (
              <Figure
                label={t("spending:subscriptions.nextPayment")}
                value={text.money(newAmount ?? expectedAmount, currency)}
                detail={text.date(nextDate)}
              />
            ) : (
              <Figure
                label={t("spending:subscriptions.status")}
                value={t(
                  status === "cancelled"
                    ? "spending:subscriptions.cancelled"
                    : "spending:subscriptions.paused",
                )}
              />
            )}
          </section>

          {late && (
            <p className="border-warning-subtle-border bg-warning-subtle text-warning-subtle-foreground flex items-start gap-2 rounded-md border px-3 py-2 text-sm">
              <Icons.Clock className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
              <span>{text.late(subscription)}</span>
            </p>
          )}

          <History subscription={subscription} history={history} />

          <Payments subscription={subscription} />

          {newAmount !== null && (
            <div className="flex flex-wrap items-center justify-between gap-2">
              <p className={note}>{text.newAmount(subscription)}</p>
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={pending}
                onClick={() => save({ expectedAmount: newAmount })}
              >
                {t("spending:subscriptions.useAmount", { amount: text.money(newAmount, currency) })}
              </Button>
            </div>
          )}

          {subscription.duplicateIds.length > 0 && (
            <div className="flex flex-wrap items-center justify-between gap-2">
              <p className={note}>{t("spending:subscriptions.duplicates")}</p>
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={pending}
                onClick={mergeDuplicates}
              >
                {t("spending:payees.merge")}
              </Button>
            </div>
          )}

          <section className="divide-border/60 divide-y border-y">
            <AmountRow
              subscription={subscription}
              pending={pending}
              onSave={(amount) => save({ expectedAmount: amount })}
            />
            <div className="py-3">
              <VariesSwitch
                checked={subscription.varies}
                // The sheet stays open: the switch shows what was saved and undoes it.
                onChange={(varies) => update.mutate({ id: subscription.id, patch: { varies } })}
                disabled={pending}
              />
            </div>
            <ScheduleRow subscription={subscription} pending={pending} onSave={save} />
            <div className="flex items-center justify-between gap-3 py-3 text-sm">
              <span className="text-muted-foreground">{t("spending:payees.transactions")}</span>
              <Link
                to={`/activities?tab=spending&payees=${payee.id}`}
                className="text-primary inline-flex items-center gap-1 font-medium underline-offset-4 hover:underline"
              >
                {transactions
                  ? t("spending:payees.transactionCount", { count: transactions })
                  : t("spending:payees.openTransactions")}
                <Icons.ChevronRight className="h-4 w-4 rtl:rotate-180" aria-hidden="true" />
              </Link>
            </div>
          </section>
          <section className="space-y-2">
            <div className="flex flex-wrap gap-2">
              {status === "active" ? (
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={pending}
                  onClick={() =>
                    save({ status: "paused" }, t("spending:subscriptions.pausedToast", named))
                  }
                >
                  {t("spending:subscriptions.markPaused")}
                </Button>
              ) : (
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={pending}
                  onClick={() =>
                    save({ status: "active" }, t("spending:subscriptions.activeToast", named))
                  }
                >
                  {t("spending:subscriptions.markActive")}
                </Button>
              )}
              {status !== "cancelled" && (
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={pending}
                  onClick={() =>
                    save({ status: "cancelled" }, t("spending:subscriptions.cancelledToast", named))
                  }
                >
                  {t("spending:subscriptions.markCancelled")}
                </Button>
              )}
              {/* Saved by mistake: it goes with the dismissed ones and is not found again. */}
              <Button
                type="button"
                variant="ghost"
                size="sm"
                disabled={pending}
                onClick={() =>
                  save(
                    { status: "dismissed" },
                    t("spending:subscriptions.notRecurringToast", named),
                  )
                }
              >
                {t("spending:subscriptions.markNotRecurring")}
              </Button>
            </div>
            <p className="text-muted-foreground text-xs">
              {t("spending:subscriptions.statusHint")}
            </p>
          </section>
        </div>
      </SheetContent>
    </Sheet>
  );
}

function Figure({ label, value, detail }: { label: string; value: string; detail?: string }) {
  return (
    <div className="bg-muted/50 rounded-md px-3 py-2">
      <p className="text-muted-foreground truncate text-xs">{label}</p>
      <p className="font-semibold tabular-nums">{value}</p>
      {detail && <p className="text-muted-foreground text-xs">{detail}</p>}
    </div>
  );
}

interface ScheduleRowProps {
  subscription: SubscriptionView;
  pending: boolean;
  onSave: (patch: UpdateSubscription) => void;
}

/** How often it comes and a day it is due, edited in place. */
function ScheduleRow({ subscription, pending, onSave }: ScheduleRowProps) {
  const { t } = useTranslation();
  const text = useSubscriptionText();
  const id = useId();
  const { cadence: savedCadence, anchorDate, nextDate, status } = subscription;
  // Any day it is due will do; the next one is the one people know.
  const savedDay = nextDate ?? anchorDate;
  const [editing, setEditing] = useState(false);
  const [cadence, setCadence] = useState(savedCadence);
  const [day, setDay] = useState<Date | undefined>(() => parseLocalDate(savedDay));
  const dayKey = day ? formatDateISO(day) : undefined;
  const cadenceChanged = cadence !== savedCadence;
  // With another cadence the day shown is saved too: the dates then follow
  // from it, not from the day it was first due.
  const patch: UpdateSubscription = {
    ...(cadenceChanged && { cadence }),
    ...(dayKey && (cadenceChanged || dayKey !== savedDay) && { anchorDate: dayKey }),
  };
  const canSave = !pending && !!dayKey && Object.keys(patch).length > 0;
  const label = t("spending:subscriptions.schedule");
  const form = useFocusOnOpen(editing);

  if (!editing) {
    return (
      <div className="flex items-center justify-between gap-3 py-3 text-sm">
        <span className="text-muted-foreground">{label}</span>
        <span className="flex items-center gap-3">
          {text.schedule({ cadence: savedCadence, nextDate, status })}
          <Button
            type="button"
            variant="link"
            size="sm"
            className="h-auto p-0"
            aria-label={t("spending:subscriptions.editSchedule")}
            onClick={() => {
              setCadence(savedCadence);
              setDay(parseLocalDate(savedDay));
              setEditing(true);
            }}
          >
            {t("common:edit")}
          </Button>
        </span>
      </div>
    );
  }
  return (
    <form
      ref={form}
      className="space-y-4 py-3"
      onSubmit={(event) => {
        event.preventDefault();
        if (canSave) onSave(patch);
      }}
    >
      <div className="space-y-2">
        <Label id={`${id}-cadence`}>{t("spending:makeRecurring.howOften")}</Label>
        <CadencePicker value={cadence} onChange={setCadence} labelledBy={`${id}-cadence`} />
      </div>
      <div className="space-y-2">
        <Label id={`${id}-day`}>{t("spending:subscriptions.dueOn")}</Label>
        <DatePickerInput
          aria-label={t("spending:subscriptions.dueOn")}
          value={day}
          onChange={(date: Date | undefined) => setDay(date)}
          disabled={pending}
        />
        <p className="text-muted-foreground text-xs">{t("spending:subscriptions.dueOnHint")}</p>
      </div>
      <div className="flex justify-end gap-2">
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={pending}
          onClick={() => setEditing(false)}
        >
          {t("common:cancel")}
        </Button>
        <Button type="submit" size="sm" disabled={!canSave}>
          {t("common:save")}
        </Button>
      </div>
    </form>
  );
}

interface AmountRowProps {
  subscription: SubscriptionView;
  pending: boolean;
  onSave: (amount: number) => void;
}

/** The expected amount, edited in place. */
function AmountRow({ subscription, pending, onSave }: AmountRowProps) {
  const { t } = useTranslation();
  const text = useSubscriptionText();
  const id = useId();
  const { currency, expectedAmount } = subscription;
  const [editing, setEditing] = useState(false);
  // Until it is edited, the saved amount is shown, also when it changes
  // elsewhere meanwhile.
  const [edited, setEdited] = useState<{ amount?: number }>();
  const amount = edited ? edited.amount : expectedAmount;
  const canSave =
    !pending &&
    amount !== undefined &&
    amount > 0 &&
    amount <= MAX_EXPECTED_AMOUNT &&
    amount !== expectedAmount;
  const label = t("spending:subscriptions.expectedAmount", { currency });
  const form = useFocusOnOpen(editing);

  if (!editing) {
    return (
      <div className="flex items-center justify-between gap-3 py-3 text-sm">
        <span className="text-muted-foreground">{label}</span>
        <span className="flex items-center gap-3 tabular-nums">
          {text.money(expectedAmount, currency)}
          <Button
            type="button"
            variant="link"
            size="sm"
            className="h-auto p-0"
            aria-label={t("spending:subscriptions.editAmount")}
            onClick={() => setEditing(true)}
          >
            {t("common:edit")}
          </Button>
        </span>
      </div>
    );
  }
  return (
    <form
      ref={form}
      className="space-y-2 py-3"
      onSubmit={(event) => {
        event.preventDefault();
        if (canSave && amount !== undefined) onSave(amount);
      }}
    >
      <Label htmlFor={`${id}-amount`}>{label}</Label>
      <MoneyInput
        id={`${id}-amount`}
        value={amount}
        onValueChange={(value, isUserEdit) => {
          if (isUserEdit) setEdited({ amount: value });
        }}
        disabled={pending}
      />
      <div className="flex justify-end gap-2">
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={pending}
          onClick={() => {
            setEditing(false);
            setEdited(undefined);
          }}
        >
          {t("common:cancel")}
        </Button>
        <Button type="submit" size="sm" disabled={!canSave}>
          {t("common:save")}
        </Button>
      </div>
    </form>
  );
}

/** The payments found for it, the newest first. */
function Payments({ subscription }: { subscription: SubscriptionView }) {
  const { t } = useTranslation();
  const text = useSubscriptionText();
  const [all, setAll] = useState(false);
  const { payments, currency } = subscription;
  const titleId = useId();
  if (payments.length === 0) return null;
  const newestFirst = [...payments].reverse();
  const shown = all ? newestFirst : newestFirst.slice(0, PAYMENTS_SHOWN);
  return (
    <section aria-labelledby={titleId} className="space-y-1">
      <h3 id={titleId} className="text-sm font-medium">
        {t("spending:subscriptions.matchedPayments")}
      </h3>
      <ul className="divide-border/60 divide-y text-sm">
        {shown.map((payment) => (
          <li key={payment.activityId} className="flex items-center justify-between gap-3 py-1.5">
            <span className="text-muted-foreground">{text.date(payment.date)}</span>
            <span className="tabular-nums">{text.money(payment.amount, currency)}</span>
          </li>
        ))}
      </ul>
      {!all && payments.length > PAYMENTS_SHOWN && (
        <Button variant="ghost" size="sm" className="-ms-3" onClick={() => setAll(true)}>
          {t("spending:payees.showMore")}
        </Button>
      )}
    </section>
  );
}

interface HistoryData {
  /** YYYY-MM, oldest first, ending with this month. */
  months: string[];
  /** What each of those months paid. */
  paid: Map<string, number>;
  total: number;
  count: number;
}

/** The payments of the months shown, by month. */
function useHistory(payments: SeriesPayment[]): HistoryData {
  const now = new Date();
  const months = Array.from({ length: HISTORY_MONTHS }, (_, index) => {
    const month = new Date(now.getFullYear(), now.getMonth() - HISTORY_MONTHS + 1 + index, 1);
    return `${month.getFullYear()}-${String(month.getMonth() + 1).padStart(2, "0")}`;
  });
  const shown = new Set(months);
  // The year up to today, so a yearly payment due later this month still counts.
  const since = formatDateISO(subYears(now, 1));
  const paid = new Map<string, number>();
  let total = 0;
  let count = 0;
  for (const payment of payments) {
    if (payment.date > since) {
      total += payment.amount;
      count += 1;
    }
    const month = payment.date.slice(0, 7);
    if (shown.has(month)) paid.set(month, (paid.get(month) ?? 0) + payment.amount);
  }
  return { months, paid, total, count };
}

interface HistoryProps {
  subscription: SubscriptionView;
  history: HistoryData;
}

/**
 * A block per month: filled when paid, outlined in amber when an expected
 * payment was not found, dashed when the next one is due. Heights follow the
 * amounts only when they differ, and the latest price changes are listed.
 */
function History({ subscription, history }: HistoryProps) {
  const { t } = useTranslation();
  const text = useSubscriptionText();
  const { formatCalendarDate } = useDateFormatting();
  const { priceChanges, currency, late, nextDate } = subscription;
  const { months, paid } = history;
  const lateMonth = late?.expectedDate.slice(0, 7);
  const nextMonth = nextDate?.slice(0, 7);
  const amounts = [...paid.values()];
  const largest = Math.max(...amounts, 0);
  const varies = new Set(amounts).size > 1;
  // Which amounts are another price is the server's to say.
  const changes = priceChanges.slice(-PRICE_CHANGES);

  return (
    <section className="space-y-2">
      <div className="flex items-baseline justify-between gap-3">
        <h3 className="text-sm font-medium">{t("spending:subscriptions.history")}</h3>
      </div>
      <div
        role="img"
        aria-label={t("spending:subscriptions.historyLabel", { count: paid.size })}
        className="flex h-8 items-end gap-1"
      >
        {months.map((month) => {
          const amount = paid.get(month);
          const height =
            amount !== undefined && varies && largest > 0
              ? `${Math.max(25, (amount / largest) * 100)}%`
              : "100%";
          return (
            <span
              key={month}
              data-month={month}
              title={amount === undefined ? undefined : text.money(amount, currency)}
              style={{ height }}
              className={cn(
                "block flex-1 rounded-sm",
                amount !== undefined
                  ? "bg-success/65"
                  : month === lateMonth
                    ? "border-warning border border-dashed"
                    : month === nextMonth
                      ? "border-muted-foreground/40 border border-dashed"
                      : "bg-muted",
              )}
            />
          );
        })}
      </div>
      <div aria-hidden="true" className="text-2xs flex gap-1">
        {months.map((month) => (
          <span
            key={month}
            className={cn(
              "flex-1 text-center",
              month === lateMonth && !paid.has(month) ? "text-warning" : "text-muted-foreground",
            )}
          >
            {formatCalendarDate(`${month}-01`, { month: "narrow" })}
          </span>
        ))}
      </div>
      {changes.map(({ date, from, to }) => (
        <p key={date} className="text-muted-foreground text-sm">
          {t("spending:subscriptions.priceChange", {
            from: text.money(from, currency),
            to: text.money(to, currency),
            date: text.date(date),
          })}
        </p>
      ))}
    </section>
  );
}
