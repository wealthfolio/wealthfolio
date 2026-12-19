import { useId, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

import {
  AnimatedToggleGroup,
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  Empty,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
  Icons,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Skeleton,
  useDateFnsLocale,
  useDateFormatting,
} from "@wealthfolio/ui";
import { Card } from "@wealthfolio/ui/components/ui/card";

import { useTaxonomy } from "@/hooks/use-taxonomies";
import { getCategoryLabel } from "@/lib/taxonomy-labels";
import { useSettingsContext } from "@/lib/settings-provider";
import { cn } from "@/lib/utils";

import { usePayeeSuggestions } from "../../../hooks/use-payees";
import { formatZonedDateKey } from "../../../lib/timezone";
import { useSubscriptionText } from "../../../hooks/use-subscription-text";
import { useSubscriptionMutations, useSubscriptions } from "../../../hooks/use-subscriptions";
import type {
  SubscriptionProposal,
  SubscriptionTotals,
  SubscriptionView,
} from "../../../types/subscription";
import { CategoryIconTile } from "../../category-chips";
import { PayeeAvatar } from "../../payee-avatar";
import { PayeeSuggestionsCallout } from "../../payee-suggestions";
import { SubscriptionSheet } from "../../subscription-sheet";

/** Rows of a list shown before the rest are asked for. */
const SHOWN = 5;
/** Found payments listed in place, which have the page to themselves. */
const SHOWN_IN_PLACE = 10;
/** Months the calendar can show from this one. */
const CALENDAR_MONTHS = 12;
/** Months the calendar can show before this one, of the payments loaded. */
const CALENDAR_PAST_MONTHS = 12;
const LABEL = "text-muted-foreground/70 text-2xs font-semibold tracking-[0.12em] uppercase";

type Order = "soonest" | "biggest";

/** YYYY-MM-DD of a date as it is written, with no timezone. */
function dayKey(date: Date) {
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(
    date.getDate(),
  ).padStart(2, "0")}`;
}

/** Whole days from one YYYY-MM-DD to another. */
function daysBetween(from: string, to: string) {
  return Math.round((Date.parse(to) - Date.parse(from)) / 86_400_000);
}

/** Today as YYYY-MM-DD in the app's timezone, as the server counts days. */
function useToday() {
  const { settings } = useSettingsContext();
  return formatZonedDateKey(new Date(), settings?.timezone?.trim() || undefined);
}

function useDaysAway() {
  const { t } = useTranslation();
  const today = useToday();
  return (date: string) => {
    const days = daysBetween(today, date);
    // A date that passed says only itself.
    if (days < 0) return null;
    if (days === 0) return t("spending:recurring.today");
    if (days === 1) return t("spending:recurring.tomorrow");
    return t("spending:recurring.inDays", { count: days });
  };
}

/** What a subscription costs a month, in its currency. */
const monthly = ({ yearlyAmount }: SubscriptionView) => yearlyAmount / 12;

/**
 * Payments that repeat, as they stand now: what they come to, what this month
 * still asks, each one by when it is due or by size, a calendar of the days
 * they fall on, and the categories the money goes to. Found ones wait for a
 * review, and inactive and dismissed ones are kept at the end.
 */
export function RecurringStage() {
  const { t } = useTranslation();
  const { data, isError, refetch } = useSubscriptions();
  const [openId, setOpenId] = useState<string>();
  const open = data?.subscriptions.find((subscription) => subscription.id === openId);
  const [reviewStarted, setReviewStarted] = useState(false);

  if (!data) {
    if (!isError) {
      return (
        <div className="space-y-6">
          <Skeleton className="h-32 rounded-xl" />
          <div className="grid gap-6 lg:grid-cols-3">
            <Skeleton className="h-96 rounded-xl lg:col-span-2" />
            <Skeleton className="h-96 rounded-xl" />
          </div>
        </div>
      );
    }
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
  const active = subscriptions.filter(({ status }) => status === "active");
  const inactive = subscriptions.filter(({ status }) => status !== "active");
  const openSheet = (subscription: SubscriptionView) => setOpenId(subscription.id);
  // Found payments are reviewed in place while none is saved, and until
  // the last is decided, so confirming the first does not move the rest away.
  const startsReview = subscriptions.length === 0 && proposals.length > 0;
  if (startsReview !== reviewStarted && (startsReview || proposals.length === 0)) {
    setReviewStarted(startsReview);
  }
  const reviewing = proposals.length > 0 && (startsReview || reviewStarted);

  if (subscriptions.length + dismissed.length + proposals.length === 0) {
    return <NoRecurring />;
  }

  const others = inactive.length + dismissed.length > 0 && (
    <div className="space-y-3 border-t pt-4">
      {inactive.length > 0 && (
        <Collapsed title={t("spending:subscriptions.inactive", { count: inactive.length })}>
          {inactive.map((subscription) => (
            <SubscriptionRow
              key={subscription.id}
              subscription={subscription}
              onOpen={() => openSheet(subscription)}
            />
          ))}
        </Collapsed>
      )}
      {dismissed.length > 0 && (
        <Collapsed title={t("spending:subscriptions.dismissed", { count: dismissed.length })}>
          {dismissed.map((subscription) => (
            <DismissedRow key={subscription.id} subscription={subscription} />
          ))}
        </Collapsed>
      )}
    </div>
  );
  const sheet = open && (
    <SubscriptionSheet key={open.id} subscription={open} onClose={() => setOpenId(undefined)} />
  );

  if (reviewing) {
    return (
      <div className="grid items-start gap-6 lg:grid-cols-3">
        <Card className="space-y-4 p-5 lg:col-span-2">
          <FoundInPlace
            proposals={proposals}
            onDone={subscriptions.length > 0 ? () => setReviewStarted(false) : undefined}
          />
          {others}
        </Card>
        <Card className="p-5 lg:sticky lg:top-4">
          <Confirmed active={active} totals={totals} currency={currency} onOpen={openSheet} />
        </Card>
        {sheet}
      </div>
    );
  }

  return (
    <div className="space-y-6">
      <Summary active={active} totals={totals} currency={currency} />
      {proposals.length > 0 && <FoundPayments proposals={proposals} />}
      <div className="grid items-start gap-6 lg:grid-cols-3">
        <Card className="space-y-6 p-5 lg:col-span-2">
          <YourRecurring active={active} onOpen={openSheet} />
          {others}
        </Card>
        <div className="space-y-6">
          <Card className="p-5">
            <DueCalendar subscriptions={subscriptions} onOpen={openSheet} />
          </Card>
          <WhereItGoes active={active} currency={currency} />
        </div>
      </div>
      {sheet}
    </div>
  );
}

/** What spending ones come to a month and a year, and what this month still asks. */
function Summary({
  active,
  totals,
  currency,
}: {
  active: SubscriptionView[];
  totals: SubscriptionTotals[];
  currency: string;
}) {
  const { t } = useTranslation();
  const { money } = useSubscriptionText();
  const { formatCalendarDate } = useDateFormatting();
  const spending = totals.find(({ direction }) => direction === "outflow");
  const income = totals.find(({ direction }) => direction === "inflow");
  const month = useToday().slice(0, 7);
  // Payments, not subscriptions, as the amounts paid and left count them: one due
  // twice this month and paid once is one paid of two. What is left is each due day
  // from the next date on, so a late one from an earlier month with nothing due in
  // this one is not counted.
  const spendingOnes = active.filter(isSpending);
  const paidCount = spendingOnes.flatMap(({ payments }) =>
    payments.filter(({ date }) => date.startsWith(month)),
  ).length;
  const dueCount =
    paidCount +
    spendingOnes.flatMap(({ nextDate, dueDates }) =>
      nextDate ? dueDates.filter((day) => day.startsWith(month) && day >= nextDate) : [],
    ).length;
  const progress = spending?.thisMonth;
  const share =
    progress && progress.paid + progress.left > 0
      ? (progress.paid / (progress.paid + progress.left)) * 100
      : 0;
  return (
    <Card className="grid gap-6 p-5 md:grid-cols-2">
      <div className="space-y-1">
        <p className={LABEL}>{t("spending:recurring.perMonth")}</p>
        {spending && spending.monthly !== null && spending.yearly !== null ? (
          <p className="tabular-nums">
            <span className="text-3xl font-semibold tracking-tight">
              {money(spending.monthly, currency)}
            </span>
            <span className="text-muted-foreground ms-1 text-sm">
              {t("spending:recurring.perMonthSuffix")}
            </span>
          </p>
        ) : (
          spending?.byCurrency.map((rate) => (
            <p key={rate.currency} className="text-xl font-semibold tabular-nums">
              {money(rate.monthly, rate.currency)}
            </p>
          ))
        )}
        <p className="text-muted-foreground text-sm tabular-nums">
          {[
            spending?.yearly != null &&
              t("spending:subscriptions.perYear", { amount: money(spending.yearly, currency) }),
            spending?.monthly === null &&
              t("spending:subscriptions.withoutRate", {
                count: spending.withoutRate,
                total: spending.count,
              }),
            t("spending:recurring.activeCount", { count: spending?.count ?? 0 }),
          ]
            .filter(Boolean)
            .join(" · ")}
        </p>
        {income?.monthly != null && (
          <p className="text-success text-xs tabular-nums">
            {t("spending:recurring.incomeLine", { amount: money(income.monthly, currency) })}
          </p>
        )}
      </div>
      <div className="space-y-2 md:border-s md:ps-6">
        <p className={LABEL}>{formatCalendarDate(`${month}-01`, { month: "long" })}</p>
        <p className="text-xl font-semibold tracking-tight tabular-nums">
          {t("spending:recurring.leftInMonth", {
            amount: progress ? money(progress.left, currency) : "—",
          })}
        </p>
        <div className="flex items-center gap-3">
          <span className="bg-foreground/5 h-1.5 min-w-0 flex-1 overflow-hidden rounded-full">
            <span
              className="bg-success/65 block h-full rounded-full transition-all"
              style={{ width: `${share}%` }}
            />
          </span>
          <span className="text-muted-foreground shrink-0 text-xs tabular-nums">
            {t("spending:recurring.paidOf", { paid: paidCount, count: dueCount })}
          </span>
        </div>
        {progress && progress.paid > 0 && (
          <p className="text-muted-foreground text-xs tabular-nums">
            {t("spending:subscriptions.paidSoFar", { amount: money(progress.paid, currency) })}
          </p>
        )}
      </div>
    </Card>
  );
}

const isSpending = ({ direction }: SubscriptionView) => direction === "outflow";

/**
 * Each active one once: due again this month, paid this month and not due
 * again in it, or due after this month.
 */
function groupByMonth(active: SubscriptionView[], month: string) {
  const comingUp: SubscriptionView[] = [];
  const paid: SubscriptionView[] = [];
  const later: SubscriptionView[] = [];
  for (const subscription of active) {
    const { nextDate, late, payments } = subscription;
    // A date already passed but still in its grace days is coming up too.
    if (late || (nextDate && nextDate.slice(0, 7) <= month)) comingUp.push(subscription);
    else if (payments.some(({ date }) => date.startsWith(month))) paid.push(subscription);
    else later.push(subscription);
  }
  return { comingUp, paid, later };
}

/** The active ones by when they are due, or by what they cost. */
function YourRecurring({
  active,
  onOpen,
}: {
  active: SubscriptionView[];
  onOpen: (subscription: SubscriptionView) => void;
}) {
  const { t } = useTranslation();
  const [order, setOrder] = useState<Order>("soonest");
  const month = useToday().slice(0, 7);
  const lastPaid = (subscription: SubscriptionView) =>
    subscription.payments[subscription.payments.length - 1]?.date ?? "";
  const sort = (rows: SubscriptionView[], date: (subscription: SubscriptionView) => string) =>
    [...rows].sort(
      (a, b) =>
        (order === "biggest" ? monthly(b) - monthly(a) : 0) ||
        date(a).localeCompare(date(b)) ||
        a.payee.name.localeCompare(b.payee.name),
    );
  const groups = groupByMonth(active, month);
  const sections = [
    {
      id: "comingUp",
      title: t("spending:recurring.comingUp"),
      rows: sort(groups.comingUp, ({ late, nextDate }) => late?.expectedDate ?? nextDate ?? ""),
    },
    { id: "paid", title: t("spending:recurring.paidThisMonth"), rows: sort(groups.paid, lastPaid) },
    {
      id: "later",
      title: t("spending:recurring.later"),
      rows: sort(groups.later, ({ nextDate }) => nextDate ?? "9999"),
    },
  ].filter(({ rows }) => rows.length > 0);

  return (
    <section className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h2 className="text-base font-semibold tracking-tight">
          {t("spending:recurring.yourRecurring")}
        </h2>
        <AnimatedToggleGroup<Order>
          variant="secondary"
          size="xs"
          items={[
            { value: "soonest", label: t("spending:recurring.soonest") },
            { value: "biggest", label: t("spending:recurring.biggest") },
          ]}
          value={order}
          onValueChange={setOrder}
          aria-label={t("spending:recurring.order")}
        />
      </div>
      {sections.length === 0 ? (
        <p className="text-muted-foreground text-sm">{t("spending:recurring.noneActive")}</p>
      ) : (
        sections.map(({ id, title, rows }) => (
          <section key={id} aria-label={title} className="space-y-1">
            <h3 className={LABEL}>{title}</h3>
            <ul className="divide-border/60 divide-y">
              {rows.map((subscription) => (
                <RecurringRow
                  key={subscription.id}
                  subscription={subscription}
                  paidThisMonth={id === "paid"}
                  onOpen={() => onOpen(subscription)}
                />
              ))}
            </ul>
          </section>
        ))
      )}
    </section>
  );
}

function RecurringRow({
  subscription,
  paidThisMonth,
  onOpen,
}: {
  subscription: SubscriptionView;
  paidThisMonth: boolean;
  onOpen: () => void;
}) {
  const { t } = useTranslation();
  const text = useSubscriptionText();
  const daysAway = useDaysAway();
  const { payee, nextDate, payments } = subscription;
  const cadence = text.schedule({ cadence: subscription.cadence, nextDate: null });
  const last = payments[payments.length - 1];
  // Income is received, not paid.
  const paidOn = isSpending(subscription)
    ? "spending:recurring.paidOn"
    : "spending:recurring.receivedOn";
  const when = paidThisMonth
    ? last && t(paidOn, { date: text.shortDate(last.date) })
    : nextDate && [text.shortDate(nextDate), daysAway(nextDate)].filter(Boolean).join(" · ");
  const note = text.rowNote(subscription);
  return (
    <li>
      <button
        type="button"
        onClick={onOpen}
        className="hover:bg-muted/40 -mx-2 flex w-[calc(100%+1rem)] items-center gap-3 rounded-md px-2 py-2.5 text-start transition-colors"
      >
        <PayeeAvatar payee={payee} className="size-9" />
        <span className="min-w-0 flex-1">
          <span dir="auto" className="block truncate text-sm font-medium rtl:text-right">
            {payee.name}
          </span>
          {/* The text in its own span: an ellipsis needs a box of its own. */}
          <span className="text-muted-foreground flex min-w-0 items-center gap-1 text-xs">
            {paidThisMonth && <Icons.Check className="text-success h-3 w-3 shrink-0" />}
            <span className="truncate">{[cadence, when].filter(Boolean).join(" · ")}</span>
          </span>
          {note && (
            <span className="text-warning mt-0.5 flex min-w-0 items-center gap-1 text-xs">
              <Icons.AlertTriangle className="h-3 w-3 shrink-0" aria-hidden="true" />
              <span className="truncate">{note}</span>
            </span>
          )}
        </span>
        <Amount {...subscription} />
      </button>
    </li>
  );
}

interface DayEntry {
  subscription: SubscriptionView;
  amount: number;
  paid: boolean;
}

/**
 * A month with the days payments fall on: paid ones filled, due ones ringed.
 * Back a year, of the payments loaded, and ahead a year, of the due days.
 */
function DueCalendar({
  subscriptions,
  onOpen,
}: {
  subscriptions: SubscriptionView[];
  onOpen: (subscription: SubscriptionView) => void;
}) {
  const { t } = useTranslation();
  const { formatCalendarDate } = useDateFormatting();
  const weekStartsOn = useDateFnsLocale().options?.weekStartsOn ?? 0;
  const [offset, setOffset] = useState(0);
  const todayKey = useToday();
  const [year, monthOfYear] = todayKey.split("-").map(Number);
  const first = new Date(year, monthOfYear - 1 + offset, 1);
  const month = dayKey(first).slice(0, 7);
  const days = new Map<string, DayEntry[]>();
  const add = (date: string, entry: DayEntry) => days.set(date, [...(days.get(date) ?? []), entry]);
  for (const subscription of subscriptions) {
    // What was paid, also by one paused or cancelled since.
    for (const { date, amount } of subscription.payments) {
      if (date.startsWith(month)) add(date, { subscription, amount, paid: true });
    }
    const { nextDate, late, newAmount, expectedAmount } = subscription;
    for (const date of subscription.dueDates) {
      // A due day before the next one was paid, on it or a day near it, which
      // shows as paid; or it was missed.
      const open = !nextDate || date >= nextDate || date === late?.expectedDate;
      if (date.startsWith(month) && open) {
        add(date, { subscription, amount: newAmount ?? expectedAmount, paid: false });
      }
    }
  }
  const lead = (first.getDay() - weekStartsOn + 7) % 7;
  const daysInMonth = new Date(first.getFullYear(), first.getMonth() + 1, 0).getDate();
  const cells = [
    ...Array.from({ length: lead }, () => null),
    ...Array.from(
      { length: daysInMonth },
      (_, index) => `${month}-${String(index + 1).padStart(2, "0")}`,
    ),
  ];
  // Income is received and expected; spending is paid and due.
  const legend = subscriptions.every(isSpending)
    ? PAID_AND_DUE.outflow
    : subscriptions.some(isSpending)
      ? PAID_AND_DUE.both
      : PAID_AND_DUE.inflow;
  const dayNames = Array.from({ length: 7 }, (_, index) =>
    formatCalendarDate(dayKey(new Date(2026, 7, 2 + ((index + weekStartsOn) % 7))), {
      weekday: "narrow",
    }),
  );

  return (
    <section className="space-y-3">
      <div className="flex items-center justify-between gap-2">
        <h2 className="text-base font-semibold tracking-tight">
          {formatCalendarDate(`${month}-01`, { month: "long", year: "numeric" })}
        </h2>
        <div className="flex gap-1">
          <Button
            variant="ghost"
            size="icon"
            className="h-7 w-7"
            disabled={offset === -CALENDAR_PAST_MONTHS}
            aria-label={t("spending:calendar.previousMonth")}
            onClick={() => setOffset(offset - 1)}
          >
            <Icons.ChevronLeft className="h-4 w-4 rtl:rotate-180" aria-hidden="true" />
          </Button>
          <Button
            variant="ghost"
            size="icon"
            className="h-7 w-7"
            disabled={offset === CALENDAR_MONTHS - 1}
            aria-label={t("spending:calendar.nextMonth")}
            onClick={() => setOffset(offset + 1)}
          >
            <Icons.ChevronRight className="h-4 w-4 rtl:rotate-180" aria-hidden="true" />
          </Button>
        </div>
      </div>
      <div className="grid grid-cols-7 gap-1 text-center text-xs">
        {dayNames.map((name, index) => (
          <span key={index} className="text-muted-foreground text-2xs py-1" aria-hidden="true">
            {name}
          </span>
        ))}
        {cells.map((day, index) => {
          if (!day) return <span key={`lead-${index}`} />;
          const entries = days.get(day) ?? [];
          const isPaid = entries.some((entry) => entry.paid);
          const isDue = entries.length > 0 && !isPaid;
          const isToday = day === todayKey;
          const className = cn(
            "mx-auto flex size-8 items-center justify-center rounded-full tabular-nums",
            isPaid && "bg-success-subtle text-success-subtle-foreground font-semibold",
            isDue && "border-foreground/40 text-foreground border font-semibold",
            entries.length === 0 && "text-muted-foreground",
            isToday && entries.length === 0 && "bg-muted text-foreground font-semibold",
            // A day with payments keeps its own look, and a dot says it is today.
            isToday && entries.length > 0 && TODAY_DOT,
          );
          const current = isToday ? ("date" as const) : undefined;
          if (entries.length === 0) {
            return (
              <span key={day} data-day={day} aria-current={current} className={className}>
                {Number(day.slice(8))}
              </span>
            );
          }
          return (
            <CalendarDay
              key={day}
              day={day}
              entries={entries}
              className={className}
              aria-current={current}
              onOpen={onOpen}
            />
          );
        })}
      </div>
      <p className="text-muted-foreground flex flex-wrap gap-x-4 gap-y-1 text-xs">
        <span className="flex items-center gap-1.5">
          <span className="bg-success/65 size-2.5 rounded-full" aria-hidden="true" />
          {t(legend.paid)}
        </span>
        <span className="flex items-center gap-1.5">
          <span className="border-foreground/40 size-2.5 rounded-full border" aria-hidden="true" />
          {t(legend.due)}
        </span>
      </p>
    </section>
  );
}

/** A dot under the number of a day that also shows payments. */
const TODAY_DOT =
  "relative after:absolute after:bottom-0.5 after:size-1 after:rounded-full after:bg-current";

/** What a calendar's marks are called, by what the payments are. */
const PAID_AND_DUE = {
  outflow: { paid: "spending:recurring.legendPaid", due: "spending:recurring.legendDue" },
  inflow: { paid: "spending:recurring.legendReceived", due: "spending:recurring.legendExpected" },
  both: {
    paid: "spending:recurring.legendPaidOrReceived",
    due: "spending:recurring.legendDueOrExpected",
  },
} as const;

interface CalendarDayProps {
  day: string;
  entries: DayEntry[];
  className: string;
  "aria-current"?: "date";
  onOpen: (subscription: SubscriptionView) => void;
}

/** A day with payments, which lists them when opened. Each opens its sheet. */
function CalendarDay({ day, entries, className, onOpen, ...props }: CalendarDayProps) {
  const { t } = useTranslation();
  const { formatCalendarDate } = useDateFormatting();
  const { money } = useSubscriptionText();
  const [open, setOpen] = useState(false);
  const label = formatCalendarDate(day, { month: "long", day: "numeric", year: "numeric" });
  const names = entries.map(({ subscription }) => subscription.payee.name).join(", ");
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger
        render={<button type="button" data-day={day} {...props} />}
        aria-label={`${label}: ${names}`}
        className={cn(
          className,
          "hover:ring-foreground/20 focus-visible:ring-ring outline-none hover:ring-2 focus-visible:ring-2",
        )}
      >
        {Number(day.slice(8))}
      </PopoverTrigger>
      <PopoverContent className="w-64 p-2" align="center">
        <p className="text-muted-foreground mb-1 px-1 text-xs font-medium">{label}</p>
        <ul>
          {entries.map(({ subscription, amount, paid }, index) => {
            const words = PAID_AND_DUE[subscription.direction];
            return (
              <li key={`${subscription.id}-${index}`}>
                <button
                  type="button"
                  onClick={() => {
                    setOpen(false);
                    onOpen(subscription);
                  }}
                  className="hover:bg-muted/60 focus-visible:ring-ring flex w-full items-center gap-2 rounded-md px-1 py-1.5 text-start text-sm outline-none focus-visible:ring-2"
                >
                  <PayeeAvatar payee={subscription.payee} className="size-6" />
                  <span className="min-w-0 flex-1">
                    <span dir="auto" className="block truncate font-medium rtl:text-right">
                      {subscription.payee.name}
                    </span>
                    <span
                      className={cn(
                        "block text-xs",
                        paid ? "text-success" : "text-muted-foreground",
                      )}
                    >
                      {t(paid ? words.paid : words.due)}
                    </span>
                  </span>
                  <span className="shrink-0 font-medium tabular-nums">
                    {money(amount, subscription.currency)}
                  </span>
                </button>
              </li>
            );
          })}
        </ul>
      </PopoverContent>
    </Popover>
  );
}

/** What the spending ones cost a month, by the category their last payment is in. */
function WhereItGoes({ active, currency }: { active: SubscriptionView[]; currency: string }) {
  const { t } = useTranslation();
  const { money } = useSubscriptionText();
  const { data: taxonomy } = useTaxonomy(SPENDING_TAXONOMY);
  const categories = new Map(
    (taxonomy?.categories ?? []).map((category) => [category.id, category]),
  );
  const groups = new Map<string, number>();
  // Amounts of one currency only add up.
  for (const subscription of active.filter((row) => isSpending(row) && row.currency === currency)) {
    const category = subscription.categoryId ? categories.get(subscription.categoryId) : undefined;
    const top = category?.parentId ? (categories.get(category.parentId) ?? category) : category;
    const key = top?.id ?? UNCATEGORIZED;
    groups.set(key, (groups.get(key) ?? 0) + monthly(subscription));
  }
  const rows = [...groups].sort((a, b) => b[1] - a[1]);
  const largest = Math.max(...rows.map(([, amount]) => amount), 0);
  if (rows.length === 0) return null;
  return (
    <Card className="space-y-3 p-5">
      <h2 className="text-base font-semibold tracking-tight">
        {t("spending:recurring.whereItGoes")}
      </h2>
      <ul className="space-y-3">
        {rows.map(([id, amount]) => {
          const category = categories.get(id);
          const name = category
            ? getCategoryLabel(t, category.taxonomyId, category.id, category.name)
            : t("spending:filters.statusUncategorized");
          return (
            <li key={id} className="flex items-center gap-3 text-sm">
              <CategoryIconTile icon={category?.icon ?? null} color={category?.color ?? null} />
              <span className="min-w-0 flex-1 space-y-1">
                <span className="flex items-baseline justify-between gap-3">
                  <span className="min-w-0 truncate">{name}</span>
                  <span className="shrink-0 tabular-nums">
                    {t("spending:recurring.amountPerMonth", { amount: money(amount, currency) })}
                  </span>
                </span>
                <span className="bg-foreground/5 block h-1.5 overflow-hidden rounded-full">
                  <span
                    className={cn(
                      "block h-full rounded-full transition-all",
                      !category?.color && "bg-foreground/40",
                    )}
                    style={{
                      width: `${largest > 0 ? (amount / largest) * 100 : 0}%`,
                      backgroundColor: category?.color ?? undefined,
                    }}
                  />
                </span>
              </span>
            </li>
          );
        })}
      </ul>
    </Card>
  );
}

const UNCATEGORIZED = "__uncategorized__";
const SPENDING_TAXONOMY = "spending_categories";

/**
 * Nothing recurring is saved or found. Recurring payments are found by payee,
 * so the payees found for transactions without one are offered first.
 */
function NoRecurring() {
  const { t } = useTranslation();
  const { data: suggestions = [] } = usePayeeSuggestions();
  return (
    // Narrow screens keep their width for the payee prompt.
    <Card className="p-2 sm:p-10">
      <Empty className="p-4 sm:p-8">
        <EmptyHeader>
          <EmptyMedia variant="icon">
            <Icons.RefreshCw />
          </EmptyMedia>
          <EmptyTitle>{t("spending:recurring.emptyTitle")}</EmptyTitle>
          <EmptyDescription>{t("spending:recurring.emptyBody")}</EmptyDescription>
        </EmptyHeader>
        {suggestions.length > 0 && (
          <EmptyContent className="max-w-xl">
            <PayeeSuggestionsCallout suggestions={suggestions} prominent />
          </EmptyContent>
        )}
      </Empty>
    </Card>
  );
}

/**
 * Beside the review, what the confirmed ones come to a month, and each of
 * them, so a confirmation shows where it went.
 */
function Confirmed({
  active,
  totals,
  currency,
  onOpen,
}: {
  active: SubscriptionView[];
  totals: SubscriptionTotals[];
  currency: string;
  onOpen: (subscription: SubscriptionView) => void;
}) {
  const { t } = useTranslation();
  const { money } = useSubscriptionText();
  const titleId = useId();
  const spending = totals.find(({ direction }) => direction === "outflow");
  const income = totals.find(({ direction }) => direction === "inflow");
  return (
    <section aria-labelledby={titleId} className="space-y-3">
      <h2 id={titleId} className="text-base font-semibold tracking-tight">
        {t("spending:recurring.yourRecurring")}
      </h2>
      {active.length === 0 ? (
        <p className="text-muted-foreground text-sm">{t("spending:recurring.confirmedEmpty")}</p>
      ) : (
        <>
          <div className="space-y-0.5">
            {spending && <p className={LABEL}>{t("spending:recurring.perMonth")}</p>}
            {spending?.monthly != null ? (
              <p className="tabular-nums">
                <span className="text-2xl font-semibold tracking-tight">
                  {money(spending.monthly, currency)}
                </span>
                <span className="text-muted-foreground ms-1 text-sm">
                  {t("spending:recurring.perMonthSuffix")}
                </span>
              </p>
            ) : (
              spending?.byCurrency.map((rate) => (
                <p key={rate.currency} className="text-xl font-semibold tabular-nums">
                  {money(rate.monthly, rate.currency)}
                </p>
              ))
            )}
            {income?.monthly != null && (
              <p className="text-success text-sm tabular-nums">
                {t("spending:recurring.incomeLine", { amount: money(income.monthly, currency) })}
              </p>
            )}
            <p className="text-muted-foreground text-xs">
              {t("spending:recurring.activeCount", { count: active.length })}
            </p>
          </div>
          <ul className="divide-border/60 divide-y border-t">
            {active.map((subscription) => (
              <RecurringRow
                key={subscription.id}
                subscription={subscription}
                paidThisMonth={false}
                onOpen={() => onOpen(subscription)}
              />
            ))}
          </ul>
        </>
      )}
    </section>
  );
}

/**
 * The payments found, to confirm or dismiss where they are listed, and the way
 * to one that was not found.
 */
function FoundInPlace({
  proposals,
  onDone,
}: {
  proposals: SubscriptionProposal[];
  /** Leaves the rest for later, once one is confirmed and there is more to show. */
  onDone?: () => void;
}) {
  const { t } = useTranslation();
  const titleId = useId();
  return (
    <section aria-labelledby={titleId}>
      <div className="mb-2 flex items-start gap-3">
        <span className="bg-muted text-muted-foreground flex size-8 shrink-0 items-center justify-center rounded-full">
          <Icons.Sparkles className="size-4" aria-hidden="true" />
        </span>
        <div className="min-w-0 flex-1">
          <h2 id={titleId} className="text-base font-semibold tracking-tight">
            {t("spending:recurring.foundTitle", { count: proposals.length })}
          </h2>
          <p className="text-muted-foreground text-sm">
            {t("spending:subscriptions.foundDescription")}
          </p>
        </div>
        {onDone && (
          <Button variant="ghost" size="sm" className="shrink-0" onClick={onDone}>
            {t("spending:recurring.doneForNow")}
          </Button>
        )}
      </div>
      <Rows shown={SHOWN_IN_PLACE}>
        {proposals.map((proposal) => (
          <ProposalRow key={keyOf(proposal)} proposal={proposal} oneLine />
        ))}
      </Rows>
      <p className="text-muted-foreground pt-3 text-xs">
        {t("spending:recurring.missingOne")}{" "}
        <Link
          to="/activities?tab=spending"
          className="text-foreground font-medium underline-offset-4 hover:underline"
        >
          {t("spending:whereIAm.openTransactions")}
        </Link>
      </p>
    </section>
  );
}

/** One line naming the payments found, and the review of them. */
function FoundPayments({ proposals }: { proposals: SubscriptionProposal[] }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const names = [...new Set(proposals.map(({ payee }) => payee.name))];
  const shown = names.slice(0, 3).join(", ");
  return (
    <div className="bg-muted/40 flex items-center justify-between gap-3 rounded-xl px-4 py-3">
      <p className="flex min-w-0 items-center gap-2 text-sm">
        <Icons.Sparkles className="text-muted-foreground h-4 w-4 shrink-0" aria-hidden="true" />
        <span className="min-w-0 max-sm:line-clamp-2 sm:truncate">
          {t("spending:recurring.spotted", {
            count: proposals.length,
            names: names.length > 3 ? `${shown}, …` : shown,
          })}
        </span>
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

function Rows({ children, shown = SHOWN }: { children: ReactNode[]; shown?: number }) {
  const { t } = useTranslation();
  const [all, setAll] = useState(false);
  return (
    <>
      <ul className="divide-border/60 divide-y">{all ? children : children.slice(0, shown)}</ul>
      {!all && children.length > shown && (
        <Button variant="ghost" size="sm" className="-ms-3" onClick={() => setAll(true)}>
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

function ProposalRow({
  proposal,
  oneLine = false,
}: {
  proposal: SubscriptionProposal;
  oneLine?: boolean;
}) {
  const { t } = useTranslation();
  const text = useSubscriptionText();
  const today = useToday();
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
      // What is confirmed keeps the payments it was found from.
      activityIds: status === "active" ? payments.map((payment) => payment.activityId) : [],
    });
  const last = payments[payments.length - 1];
  return (
    <DecisionRow
      series={proposal}
      note={
        last &&
        t("spending:subscriptions.found", {
          count: payments.length,
          // A yearly payment's last one is in another year: name it.
          date: last.date.startsWith(today.slice(0, 4))
            ? text.shortDate(last.date)
            : text.date(last.date),
        })
      }
      pending={decide.isPending}
      oneLine={oneLine}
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
  /**
   * How often and the note on one line, the amount and the buttons beside
   * them, for a list as wide as the page. A found payment's next date can be
   * past, so it is left out there.
   */
  oneLine?: boolean;
}

/** A series that is not a subscription, or not yet. */
function DecisionRow({ series, note, pending, onConfirm, onDismiss, oneLine }: DecisionRowProps) {
  const { t } = useTranslation();
  const text = useSubscriptionText();
  const { payee } = series;
  const buttons = (
    <>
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
    </>
  );
  if (oneLine) {
    return (
      <li className="hover:bg-muted/30 -mx-2 flex flex-wrap items-center gap-x-3 gap-y-2 rounded-md px-2 py-2.5 transition-colors">
        <PayeeAvatar payee={payee} className="size-8" />
        <div className="min-w-0 flex-1 basis-40">
          <p dir="auto" className="truncate text-sm font-medium rtl:text-right">
            {payee.name}
          </p>
          <p className="text-muted-foreground text-xs">
            {[text.schedule({ ...series, nextDate: null }), note].filter(Boolean).join(" · ")}
          </p>
        </div>
        <div className="ms-auto flex min-w-0 flex-wrap items-center justify-end gap-x-3 gap-y-2">
          <span className="min-w-20 text-end">
            <Amount {...series} />
          </span>
          <span className="flex gap-1.5">{buttons}</span>
        </div>
      </li>
    );
  }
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
          <div className="ms-auto flex shrink-0 gap-1.5">{buttons}</div>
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
          <span dir="auto" className="block truncate text-sm font-medium rtl:text-right">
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

/**
 * Income has a sign, as both kinds are in one list. While a new price is
 * offered it is the amount, as in the calendar and the sheet.
 */
function Amount({
  direction,
  expectedAmount,
  newAmount,
  currency,
}: Pick<SubscriptionProposal, "direction" | "expectedAmount" | "currency"> & {
  newAmount?: number | null;
}) {
  const { money } = useSubscriptionText();
  const isIncome = direction === "inflow";
  return (
    <span
      className={cn("shrink-0 text-sm tabular-nums", isIncome ? "text-success" : "font-medium")}
    >
      {isIncome && "+"}
      {money(newAmount ?? expectedAmount, currency)}
    </span>
  );
}
