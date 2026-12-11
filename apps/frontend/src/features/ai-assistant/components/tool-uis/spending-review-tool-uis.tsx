import { updateToolResult } from "@/adapters";
import { usePayeeMutations, useSetActivityPayees } from "@/features/spending/hooks/use-payees";
import { useSubscriptionMutations } from "@/features/spending/hooks/use-subscriptions";
import { useSubscriptionText } from "@/features/spending/hooks/use-subscription-text";
import { cn } from "@/lib/utils";
import type { PaymentDirection, SubscriptionStatus } from "@/features/spending/types/subscription";
import type { ToolCallMessagePartProps } from "@assistant-ui/react";
import { makeAssistantToolUI } from "@assistant-ui/react";
import { Badge, Button, Spinner, useDateFormatting, useNumberFormatting } from "@wealthfolio/ui";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import type { ComponentType, ReactNode } from "react";
import { memo, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { useRuntimeContext } from "../../hooks/use-runtime-context";
import { ChatPayeeAvatar } from "./payees-recurring-tool-uis";
import { SpendingCard, SpendingCardSkeleton, useSpendingAmount } from "./spending-card-shared";
import { unwrapSpendingResult } from "./spending-result-utils";
import type {
  PayeeChangeOutput,
  RecurringChangeOutput,
  ReviewedDraft,
  TransactionPayeesOutput,
} from "./spending-tool-types";

/**
 * Cards for the assistant's Spending reviews. Each tool only drafts; the
 * card's button saves that exact draft through the app's own mutation, then
 * marks the tool result applied so a reopened chat shows it as done.
 */

type ToolArgs = Record<string, unknown>;
type CardProps<T> = Omit<ToolCallMessagePartProps<ToolArgs, T>, "result"> & { result?: unknown };

/** Saves a draft once, then records it in the chat. */
function useApplyDraft(result: ReviewedDraft | undefined, toolCallId: string | undefined) {
  const threadId = useRuntimeContext().currentThreadId;
  const [applied, setApplied] = useState(false);
  const [pending, setPending] = useState(false);
  const [saveError, setSaveError] = useState(false);
  const [chatError, setChatError] = useState(false);

  const apply = async (save: () => Promise<unknown>) => {
    setSaveError(false);
    setChatError(false);
    setPending(true);
    try {
      await save();
    } catch (error) {
      setSaveError(true);
      console.error("Failed to save the reviewed Spending change:", error);
      return;
    } finally {
      setPending(false);
    }
    setApplied(true);
    if (!threadId || !toolCallId) {
      setChatError(true);
      return;
    }
    try {
      await updateToolResult({
        threadId,
        toolCallId,
        resultPatch: { draftStatus: "applied", submittedAt: new Date().toISOString() },
      });
    } catch (error) {
      setChatError(true);
      console.error("Failed to update the Spending review tool result:", error);
    }
  };

  return {
    apply,
    pending,
    saveError,
    chatError,
    isApplied: applied || result?.draftStatus === "applied",
  };
}

type IconComponent = ComponentType<{ className?: string }>;

interface ReviewCardProps {
  title: string;
  icon: IconComponent;
  /** What saving does, beside the button. */
  effect?: ReactNode;
  isApplied: boolean;
  badge?: string;
  children?: ReactNode;
  action: {
    label: string;
    doneLabel: string;
    destructive?: boolean;
    pending: boolean;
    saveError: boolean;
    chatError: boolean;
    onClick: () => void;
  };
}

function ReviewCard({
  title,
  icon: Icon,
  effect,
  isApplied,
  badge,
  children,
  action,
}: ReviewCardProps) {
  const { t } = useTranslation();
  return (
    <SpendingCard
      title={title}
      icon={<Icon className="text-muted-foreground h-4 w-4 shrink-0" />}
      badge={
        isApplied ? (
          <Badge variant="success-subtle" className="shrink-0 gap-1">
            <Icons.Check className="h-3 w-3" />
            {t("ai:spendingReview.saved")}
          </Badge>
        ) : (
          <Badge variant="secondary" className="shrink-0">
            {badge ?? t("ai:spendingReview.draft")}
          </Badge>
        )
      }
    >
      <div className="space-y-3">
        {children}
        <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2 border-t pt-3">
          <div className="text-muted-foreground min-w-0 flex-1 basis-48 text-xs">{effect}</div>
          <Button
            size="sm"
            className="ms-auto rounded-full"
            variant={action.destructive && !isApplied ? "destructive" : "default"}
            onClick={action.onClick}
            disabled={isApplied || action.pending}
          >
            {action.pending ? (
              <Spinner className="me-2 h-4 w-4" />
            ) : isApplied ? (
              <Icons.Check className="me-2 h-4 w-4" />
            ) : null}
            {isApplied
              ? action.doneLabel
              : action.saveError
                ? t("ai:spendingReview.retry")
                : action.label}
          </Button>
        </div>
        {action.saveError ? (
          <p className="text-destructive text-xs">{t("ai:spendingReview.notSaved")}</p>
        ) : null}
        {action.chatError ? (
          <p className="text-destructive text-xs">{t("ai:spendingReview.chatNotUpdated")}</p>
        ) : null}
      </div>
    </SpendingCard>
  );
}

/** A payee with its avatar, a line under its name, and what sits at its end. */
function PayeeLine({
  payee,
  struck,
  detail,
  end,
  className,
}: {
  payee: { id: string; name: string };
  /** Shown crossed out: the name that goes away. */
  struck?: string;
  detail?: ReactNode;
  end?: ReactNode;
  className?: string;
}) {
  return (
    <div className={cn("flex min-w-0 items-center gap-3", className)}>
      <ChatPayeeAvatar payee={payee} className="size-9" />
      <div className="min-w-0 flex-1">
        {struck ? (
          <p
            dir="auto"
            className="text-muted-foreground truncate text-xs line-through rtl:text-right"
          >
            {struck}
          </p>
        ) : null}
        <p dir="auto" className="truncate text-sm font-medium rtl:text-right">
          {payee.name}
        </p>
        {detail ? <p className="text-muted-foreground truncate text-xs">{detail}</p> : null}
      </div>
      {end}
    </div>
  );
}

/** "Before → after", the arrow following the reading direction. */
function Change({ from, to }: { from: ReactNode; to: ReactNode }) {
  return (
    <span className="inline-flex shrink-0 items-center gap-1.5">
      {from}
      <Icons.ArrowRight className="text-muted-foreground h-3.5 w-3.5 shrink-0 rtl:rotate-180" />
      {to}
    </span>
  );
}

/** One thing a change does, marked as kept or as lost. */
function Consequence({ kept, children }: { kept?: boolean; children: ReactNode }) {
  return (
    <li className="flex items-start gap-2">
      {kept ? (
        <Icons.Check className="text-success mt-0.5 h-3.5 w-3.5 shrink-0" />
      ) : (
        <Icons.X className="text-destructive mt-0.5 h-3.5 w-3.5 shrink-0" />
      )}
      <span>{children}</span>
    </li>
  );
}

// ============================================================================
// prepare_payee_change: rename, merge or delete a payee
// ============================================================================

export function PayeeChangeContentImpl({
  result: raw,
  status,
  toolCallId,
}: CardProps<PayeeChangeOutput>) {
  const { t } = useTranslation();
  const result = useMemo(() => unwrapSpendingResult<PayeeChangeOutput>(raw), [raw]);
  const { update, merge, remove } = usePayeeMutations();
  const draft = useApplyDraft(result, toolCallId);

  if (status?.type === "running") {
    return <SpendingCardSkeleton title={t("ai:spendingReview.drafting")} />;
  }
  const change = result?.change;
  if (!change) return null;
  const counts = result.counts;
  const transactions = (count: number | undefined) =>
    count === undefined ? undefined : t("ai:spendingCards.transactionsCount", { count });

  const save = () => {
    if (change.action === "rename" && change.name) {
      return update.mutateAsync({ id: change.payeeId, patch: { name: change.name } });
    }
    if (change.action === "merge" && change.targetPayeeId) {
      return merge.mutateAsync({ id: change.payeeId, targetId: change.targetPayeeId });
    }
    if (change.action === "delete") return remove.mutateAsync(change.payeeId);
    return Promise.reject(new Error("Incomplete payee change"));
  };

  const texts = {
    rename: {
      icon: Icons.Pencil,
      title: t("ai:spendingReview.renameTitle"),
      effect: t("ai:spendingReview.renameEffect"),
      label: t("ai:spendingReview.renameButton"),
      done: t("ai:spendingReview.renamed"),
    },
    merge: {
      icon: Icons.Users,
      title: t("ai:spendingReview.mergeTitle"),
      effect: t("ai:spendingReview.mergeEffect", { target: change.expectedTargetName ?? "" }),
      label: t("ai:spendingReview.mergeButton"),
      done: t("ai:spendingReview.merged"),
    },
    delete: {
      icon: Icons.Trash,
      title: t("ai:spendingReview.deleteTitle"),
      effect: t("ai:spendingReview.cantUndo"),
      label: t("ai:spendingReview.deleteButton"),
      done: t("ai:spendingReview.deleted"),
    },
  }[change.action];

  const payee = { id: change.payeeId, name: change.expectedName };
  return (
    <ReviewCard
      title={texts.title}
      icon={texts.icon}
      effect={texts.effect}
      isApplied={draft.isApplied}
      action={{
        label: texts.label,
        doneLabel: texts.done,
        destructive: change.action === "delete",
        pending: draft.pending,
        saveError: draft.saveError,
        chatError: draft.chatError,
        onClick: () => void draft.apply(save),
      }}
    >
      {change.action === "rename" ? (
        <PayeeLine
          payee={{ id: change.payeeId, name: change.name ?? "" }}
          struck={change.expectedName}
          detail={transactions(counts?.transactionCount)}
        />
      ) : null}
      {change.action === "merge" ? (
        <div className="grid grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] items-center gap-3">
          <PayeeLine payee={payee} detail={transactions(counts?.transactionCount)} />
          <Icons.ArrowRight className="text-muted-foreground h-4 w-4 shrink-0 rtl:rotate-180" />
          <PayeeLine
            payee={{ id: change.targetPayeeId ?? "", name: change.expectedTargetName ?? "" }}
            detail={transactions(result.targetCounts?.transactionCount)}
          />
        </div>
      ) : null}
      {change.action === "delete" ? (
        <>
          <PayeeLine payee={payee} />
          {counts ? (
            <ul className="text-muted-foreground space-y-1.5 text-xs">
              {counts.transactionCount > 0 ? (
                <Consequence kept>
                  {t("ai:spendingReview.deleteKeeps", { count: counts.transactionCount })}
                </Consequence>
              ) : null}
              {counts.ruleCount > 0 ? (
                <Consequence>
                  {t("ai:spendingReview.deleteRules", { count: counts.ruleCount })}
                </Consequence>
              ) : null}
              {counts.recurringCount ? (
                <Consequence>
                  {t("ai:spendingReview.deleteRecurring", { count: counts.recurringCount })}
                </Consequence>
              ) : null}
              {counts.mergedCount > 0 ? (
                <Consequence>
                  {t("ai:spendingReview.deleteMerged", { count: counts.mergedCount })}
                </Consequence>
              ) : null}
            </ul>
          ) : null}
        </>
      ) : null}
    </ReviewCard>
  );
}

// ============================================================================
// prepare_transaction_payees: set or clear the payee of transactions
// ============================================================================

export function TransactionPayeesContentImpl({
  result: raw,
  status,
  toolCallId,
}: CardProps<TransactionPayeesOutput>) {
  const { t } = useTranslation();
  const dates = useDateFormatting();
  const amount = useSpendingAmount();
  const result = useMemo(() => unwrapSpendingResult<TransactionPayeesOutput>(raw), [raw]);
  const setPayees = useSetActivityPayees();
  const draft = useApplyDraft(result, toolCallId);

  if (status?.type === "running") {
    return <SpendingCardSkeleton title={t("ai:spendingReview.drafting")} />;
  }
  const change = result?.change;
  if (!change) return null;

  const count = change.expected.length;
  const clears = !change.payeeId && !change.newPayeeName;
  const save = () =>
    setPayees.mutateAsync({
      activityIds: change.expected.map((row) => row.activityId),
      payee: change.payeeId
        ? { id: change.payeeId }
        : change.newPayeeName
          ? { name: change.newPayeeName }
          : null,
    });
  const rows = result.transactions ?? [];

  return (
    <ReviewCard
      title={
        clears
          ? t("ai:spendingReview.clearTitle", { count })
          : t("ai:spendingReview.setTitle", { count })
      }
      icon={clears ? Icons.Eraser : Icons.Store}
      effect={clears ? t("ai:spendingReview.clearEffect") : t("ai:spendingReview.setEffect")}
      badge={result.createsPayee ? t("ai:spendingReview.newPayee") : undefined}
      isApplied={draft.isApplied}
      action={{
        label: clears ? t("ai:spendingReview.clearButton") : t("ai:spendingReview.setButton"),
        doneLabel: clears ? t("ai:spendingReview.cleared") : t("ai:spendingReview.set"),
        pending: draft.pending,
        saveError: draft.saveError,
        chatError: draft.chatError,
        onClick: () => void draft.apply(save),
      }}
    >
      {clears ? null : (
        <PayeeLine
          payee={{
            id: change.payeeId ?? "",
            name: result.payeeName ?? change.newPayeeName ?? "",
          }}
        />
      )}
      {/* Every row the button changes, as the Transactions page names it. */}
      <ul className="divide-border/60 max-h-72 divide-y overflow-y-auto text-xs">
        {rows.map((row) => (
          <li key={row.activityId} className="flex items-center gap-3 py-2">
            <span className="text-muted-foreground w-12 shrink-0 tabular-nums">
              {dates.formatDate(row.date, { month: "short", day: "numeric" })}
            </span>
            <span dir="auto" className="min-w-0 flex-1 truncate rtl:text-right">
              {row.description || row.notes || "—"}
            </span>
            {row.payeeName ? (
              <Badge variant="secondary" className="hidden max-w-32 shrink-0 sm:inline-flex">
                <span dir="auto" className="truncate">
                  {t("ai:spendingReview.wasPayee", { name: row.payeeName })}
                </span>
              </Badge>
            ) : null}
            <span className="shrink-0 text-end font-medium whitespace-nowrap tabular-nums">
              {row.netAmount !== undefined
                ? amount(row.netAmount, row.currency)
                : row.amount === null
                  ? "—"
                  : amount(row.amount, row.currency)}
            </span>
          </li>
        ))}
      </ul>
    </ReviewCard>
  );
}

// ============================================================================
// prepare_recurring_payment_change: decide a proposal, or change a saved one
// ============================================================================

type StatusText = Record<SubscriptionStatus, string>;

const STATUS_BADGES: Record<SubscriptionStatus, "success-subtle" | "warning-subtle" | "secondary"> =
  {
    active: "success-subtle",
    paused: "warning-subtle",
    cancelled: "secondary",
    dismissed: "secondary",
  };

export function RecurringChangeContentImpl({
  result: raw,
  status,
  toolCallId,
}: CardProps<RecurringChangeOutput>) {
  const { t } = useTranslation();
  const text = useSubscriptionText();
  const { formatPercent } = useNumberFormatting();
  const result = useMemo(() => unwrapSpendingResult<RecurringChangeOutput>(raw), [raw]);
  const { decide, update } = useSubscriptionMutations();
  const draft = useApplyDraft(result, toolCallId);

  if (status?.type === "running") {
    return <SpendingCardSkeleton title={t("ai:spendingReview.drafting")} />;
  }
  const change = result?.change;
  if (!change || (!("decide" in change) && !("update" in change))) return null;

  const statuses: StatusText = {
    active: t("ai:spendingReview.statusActive"),
    paused: t("ai:spendingReview.statusPaused"),
    cancelled: t("ai:spendingReview.statusCancelled"),
    dismissed: t("ai:spendingReview.statusDismissed"),
  };
  const statusBadge = (value: SubscriptionStatus) => (
    <Badge variant={STATUS_BADGES[value]}>{statuses[value]}</Badge>
  );
  const payee = result.payee ?? { id: "", name: "" };
  /** An amount as the Recurring page shows it: income with a plus. */
  const signed = (value: number, currency: string, direction: PaymentDirection | undefined) =>
    `${direction === "inflow" ? "+" : ""}${text.money(value, currency)}`;
  const action = {
    pending: draft.pending,
    saveError: draft.saveError,
    chatError: draft.chatError,
  };

  if ("decide" in change) {
    const decision = change.decide;
    const confirms = decision.status === "active";
    const paymentCount = result.paymentCount ?? decision.activityIds?.length ?? 0;
    return (
      <ReviewCard
        title={confirms ? t("ai:spendingReview.confirmTitle") : t("ai:spendingReview.dismissTitle")}
        icon={confirms ? Icons.Repeat : Icons.XCircle}
        effect={
          confirms
            ? t("ai:spendingReview.confirmEffect", { count: paymentCount })
            : t("ai:spendingReview.dismissEffect")
        }
        isApplied={draft.isApplied}
        action={{
          ...action,
          label: confirms ? t("ai:spendingReview.confirm") : t("ai:spendingReview.dismiss"),
          doneLabel: confirms ? t("ai:spendingReview.confirmed") : t("ai:spendingReview.dismissed"),
          onClick: () => void draft.apply(() => decide.mutateAsync(decision)),
        }}
      >
        <PayeeLine
          payee={payee}
          detail={text.schedule({ cadence: decision.cadence, nextDate: result.nextDate ?? null })}
          end={
            <span
              className={cn(
                "shrink-0 text-base font-medium tabular-nums",
                decision.direction === "inflow" && "text-success",
              )}
            >
              {signed(decision.expectedAmount, decision.currency, decision.direction)}
            </span>
          }
        />
      </ReviewCard>
    );
  }

  const { subscriptionId, patch, currentStatus, currentAmount } = change.update;
  const newStatus = patch.status ?? null;
  const newAmount = patch.expectedAmount ?? null;
  const currency = result.currency ?? "";
  const kind = newStatus ?? "price";
  const texts = {
    active: [Icons.Repeat, t("ai:spendingReview.resumeTitle"), t("ai:spendingReview.resume")],
    paused: [Icons.PauseCircle, t("ai:spendingReview.pauseTitle"), t("ai:spendingReview.pause")],
    cancelled: [Icons.XCircle, t("ai:spendingReview.cancelTitle"), t("ai:spendingReview.cancel")],
    dismissed: [Icons.XCircle, t("ai:spendingReview.dismissTitle"), t("ai:spendingReview.dismiss")],
    price: [Icons.TrendingUp, t("ai:spendingReview.priceTitle"), t("ai:spendingReview.price")],
  }[kind] as [IconComponent, string, string];
  // Only what the draft sets: the rest of the subscription stays as it is.
  const saved = {
    ...(newStatus ? { status: newStatus } : {}),
    ...(newAmount !== null ? { expectedAmount: newAmount } : {}),
  };
  const priceChange =
    newAmount !== null && currentAmount !== 0 ? newAmount / currentAmount - 1 : null;

  return (
    <ReviewCard
      title={texts[1]}
      icon={texts[0]}
      effect={
        // Only an active payment is expected again.
        newAmount !== null && (newStatus ?? currentStatus) === "active"
          ? t("ai:spendingReview.priceEffect")
          : undefined
      }
      isApplied={draft.isApplied}
      action={{
        ...action,
        label: texts[2],
        doneLabel: t("ai:spendingReview.saved"),
        onClick: () =>
          void draft.apply(() => update.mutateAsync({ id: subscriptionId, patch: saved })),
      }}
    >
      <PayeeLine
        payee={payee}
        detail={[
          result.cadence
            ? text.schedule({ cadence: result.cadence, nextDate: result.nextDate ?? null })
            : null,
          newAmount === null ? signed(currentAmount, currency, result.direction) : null,
        ]
          .filter(Boolean)
          .join(" · ")}
        end={
          <div className="flex shrink-0 flex-col items-end gap-1.5">
            {newStatus && newStatus !== currentStatus ? (
              <Change from={statusBadge(currentStatus)} to={statusBadge(newStatus)} />
            ) : newAmount === null ? (
              statusBadge(currentStatus)
            ) : null}
            {newAmount !== null ? (
              <div className="text-end">
                <p className="text-muted-foreground text-xs tabular-nums line-through">
                  {signed(currentAmount, currency, result.direction)}
                </p>
                <p className="flex items-center justify-end gap-1.5 text-base font-medium tabular-nums">
                  {signed(newAmount, currency, result.direction)}
                  {priceChange !== null && priceChange !== 0 ? (
                    <Badge variant={priceChange > 0 ? "warning-subtle" : "success-subtle"}>
                      {formatPercent(priceChange, { digits: 0, signDisplay: "exceptZero" })}
                    </Badge>
                  ) : null}
                </p>
              </div>
            ) : null}
          </div>
        }
      />
    </ReviewCard>
  );
}

const PayeeChangeContent = memo(PayeeChangeContentImpl);
const TransactionPayeesContent = memo(TransactionPayeesContentImpl);
const RecurringChangeContent = memo(RecurringChangeContentImpl);

export const PayeeChangeToolUI = makeAssistantToolUI<ToolArgs, PayeeChangeOutput>({
  toolName: "prepare_payee_change",
  render: (props) => <PayeeChangeContent {...props} />,
});

export const TransactionPayeesToolUI = makeAssistantToolUI<ToolArgs, TransactionPayeesOutput>({
  toolName: "prepare_transaction_payees",
  render: (props) => <TransactionPayeesContent {...props} />,
});

export const RecurringChangeToolUI = makeAssistantToolUI<ToolArgs, RecurringChangeOutput>({
  toolName: "prepare_recurring_payment_change",
  render: (props) => <RecurringChangeContent {...props} />,
});
