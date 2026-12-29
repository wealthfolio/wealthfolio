import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import {
  Button,
  DropdownMenuItem,
  Icons,
  Label,
  MoneyInput,
  RadioGroup,
  RadioGroupItem,
  Switch,
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@wealthfolio/ui";

import { ActivityStatus } from "@/lib/constants";
import { useSettingsContext } from "@/lib/settings-provider";
import { cn } from "@/lib/utils";

import { useCreatePayee, usePayeeIndex, useSetActivityPayees } from "../hooks/use-payees";
import { useSubscriptionMutations, useSubscriptions } from "../hooks/use-subscriptions";
import { useSubscriptionText } from "../hooks/use-subscription-text";
import { formatZonedDateKey } from "../lib/timezone";
import type { CashActivity } from "../types/cash-activity";
import type { PayeeValue } from "../types/payee";
import {
  MAX_EXPECTED_AMOUNT,
  type PaymentDirection,
  type SubscriptionCadence,
  type SubscriptionView,
} from "../types/subscription";
import { PayeeAvatar } from "./payee-avatar";
import { PayeeField } from "./payee-picker";

const CADENCES: SubscriptionCadence[] = ["weekly", "biweekly", "monthly", "quarterly", "yearly"];

/**
 * Which way a transaction pays, as recurring payments count them: posted
 * spending that goes out, or posted income that comes in. Fully excluded
 * payments are hidden from the recurring overview.
 */
export function recurringDirection(activity: CashActivity): PaymentDirection | null {
  if (activity.status !== ActivityStatus.POSTED) return null;
  if (activity.cashFlowBucket === "spending" && activity.netAmount < 0) {
    return activity.visibleSpendingAmount === 0 ? null : "outflow";
  }
  if (activity.cashFlowBucket === "income" && activity.netAmount > 0) {
    return activity.visibleIncomeAmount === 0 ? null : "inflow";
  }
  return null;
}

interface RecurringActionOptions {
  onView: (subscription: SubscriptionView) => void;
  onMake: () => void;
  /** False while its menu is closed, so the payments are read only once it opens. */
  enabled?: boolean;
}

/**
 * A menu's way to a transaction's recurring payment: the saved one it paid,
 * the found one it is part of, or a new one.
 */
export function useRecurringAction(
  activity: CashActivity,
  { onView, onMake, enabled = true }: RecurringActionOptions,
) {
  const { t } = useTranslation();
  const { data } = useSubscriptions(enabled);
  const { decide } = useSubscriptionMutations();
  const paid = ({ payments }: { payments: { activityId: string }[] }) =>
    payments.some((payment) => payment.activityId === activity.id);
  const saved = data?.subscriptions.find(paid);
  const found = saved ? undefined : data?.proposals.find(paid);

  if (saved) {
    return {
      label: t("spending:transactions.viewRecurring"),
      disabled: false,
      onClick: () => onView(saved),
    };
  }
  if (found) {
    const { payee, payments, direction, currency, cadence, anchorDate, expectedAmount } = found;
    return {
      label: t("spending:transactions.confirmRecurring"),
      disabled: decide.isPending,
      onClick: () =>
        decide.mutate(
          {
            payeeId: payee.id,
            direction,
            currency,
            cadence,
            anchorDate,
            expectedAmount,
            status: "active",
            activityIds: payments.map((payment) => payment.activityId),
          },
          {
            onSuccess: () =>
              toast.success(t("spending:transactions.nowRecurring", { name: payee.name })),
          },
        ),
    };
  }
  // Before the payments are read, a new one is all it can offer.
  return { label: t("spending:transactions.makeRecurring"), disabled: !data, onClick: onMake };
}

interface RecurringMenuItemProps {
  activity: CashActivity;
  onView: (subscription: SubscriptionView) => void;
  onMake: () => void;
}

/**
 * The row menu's item for a transaction's recurring payment. Rendered only
 * while the menu is open, so the payments are read only then.
 */
export function RecurringMenuItem({ activity, onView, onMake }: RecurringMenuItemProps) {
  const { label, disabled, onClick } = useRecurringAction(activity, { onView, onMake });
  return (
    <DropdownMenuItem disabled={disabled} onClick={onClick}>
      <Icons.RefreshCw className="me-2 h-4 w-4" aria-hidden="true" />
      {label}
    </DropdownMenuItem>
  );
}

interface MakeRecurringSheetProps {
  activity: CashActivity;
  direction: PaymentDirection;
  onClose: () => void;
}

/**
 * Saves a transaction's payment as recurring: its payee, its amount, and how
 * often it comes, from its day on. The transaction is kept with it, and the
 * other payments of that schedule are found as for any other.
 */
export function MakeRecurringSheet({ activity, direction, onClose }: MakeRecurringSheetProps) {
  const { t } = useTranslation();
  const id = useId();
  const text = useSubscriptionText();
  const { settings } = useSettingsContext();
  const { decide } = useSubscriptionMutations();
  const index = usePayeeIndex();
  const createPayee = useCreatePayee();
  const setPayees = useSetActivityPayees();
  const [payee, setPayee] = useState<PayeeValue | null>(
    activity.payee ? { id: activity.payee.id } : null,
  );
  const [amount, setAmount] = useState<number | undefined>(
    direction === "inflow"
      ? (activity.visibleIncomeAmount ?? activity.netAmount)
      : Math.abs(activity.netAmount),
  );
  const [cadence, setCadence] = useState<SubscriptionCadence>("monthly");
  const [varies, setVaries] = useState(false);
  const pending = decide.isPending || createPayee.isPending || setPayees.isPending;
  // Checked here too: a refused amount would leave the payee already set.
  const canSave =
    !pending &&
    payee !== null &&
    amount !== undefined &&
    amount > 0 &&
    amount <= MAX_EXPECTED_AMOUNT;
  const anchorDate = formatZonedDateKey(
    new Date(activity.activityDate),
    settings?.timezone?.trim() || undefined,
  );

  const save = async () => {
    if (!canSave || amount === undefined || payee === null) return;
    try {
      // Recurring payments are kept by payee: a transaction without one gets it first.
      let target: { id: string; name: string } | undefined = activity.payee ?? undefined;
      if (!target) {
        target =
          "id" in payee
            ? { id: payee.id, name: index?.get(payee.id)?.name ?? "" }
            : await createPayee.mutateAsync(payee.name);
        await setPayees.mutateAsync({ activityIds: [activity.id], payee: { id: target.id } });
      }
      await decide.mutateAsync({
        payeeId: target.id,
        direction,
        currency: activity.currency,
        cadence,
        anchorDate,
        expectedAmount: amount,
        status: "active",
        activityIds: [activity.id],
        varies,
      });
      toast.success(t("spending:transactions.nowRecurring", { name: target.name }));
      onClose();
    } catch {
      // The mutations report the error; the sheet stays open to try again.
    }
  };

  return (
    <Sheet open onOpenChange={(open) => !open && !pending && onClose()}>
      <SheetContent className="flex w-full flex-col gap-0 overflow-hidden p-0 sm:max-w-md">
        <SheetHeader className="border-b px-6 py-5">
          <SheetTitle>{t("spending:makeRecurring.title")}</SheetTitle>
          <SheetDescription>{t("spending:makeRecurring.description")}</SheetDescription>
        </SheetHeader>
        <form
          className="flex min-h-0 flex-1 flex-col"
          onSubmit={(event) => {
            event.preventDefault();
            void save();
          }}
        >
          <div className="min-h-0 flex-1 space-y-5 overflow-y-auto px-6 py-5">
            <div className="space-y-2">
              <Label id={`${id}-payee`}>{t("spending:makeRecurring.payee")}</Label>
              {activity.payee ? (
                <div className="flex items-center gap-3">
                  <PayeeAvatar payee={activity.payee} className="size-8" />
                  <span dir="auto" className="truncate font-medium">
                    {activity.payee.name}
                  </span>
                </div>
              ) : (
                <>
                  <PayeeField
                    value={payee}
                    onChange={setPayee}
                    canCreate
                    suggestedName={activity.suggestedPayeeName}
                    placeholder={t("spending:makeRecurring.choosePayee")}
                    aria-labelledby={`${id}-payee`}
                  />
                  <p className="text-muted-foreground text-xs">
                    {t("spending:makeRecurring.payeeNeeded")}
                  </p>
                </>
              )}
            </div>

            <div className="space-y-2">
              <Label htmlFor={`${id}-amount`}>
                {t("spending:subscriptions.expectedAmount", { currency: activity.currency })}
              </Label>
              <MoneyInput
                id={`${id}-amount`}
                value={amount}
                onValueChange={(value) => setAmount(value)}
                disabled={pending}
              />
              <VariesSwitch checked={varies} onChange={setVaries} disabled={pending} />
            </div>

            <div className="space-y-2">
              <Label id={`${id}-cadence`}>{t("spending:makeRecurring.howOften")}</Label>
              <CadencePicker value={cadence} onChange={setCadence} labelledBy={`${id}-cadence`} />
              <p className="text-muted-foreground text-xs">
                {t("spending:makeRecurring.from", { date: text.date(anchorDate) })}
              </p>
            </div>
          </div>
          <div className="flex justify-end gap-2 border-t px-6 py-4">
            <Button type="button" variant="outline" disabled={pending} onClick={onClose}>
              {t("common:cancel")}
            </Button>
            <Button type="submit" disabled={!canSave}>
              {t("spending:makeRecurring.save")}
            </Button>
          </div>
        </form>
      </SheetContent>
    </Sheet>
  );
}

interface VariesSwitchProps {
  checked: boolean;
  onChange: (varies: boolean) => void;
  disabled?: boolean;
}

/** Whether the amount differs each time, as a utility bill's does. */
export function VariesSwitch({ checked, onChange, disabled }: VariesSwitchProps) {
  const { t } = useTranslation();
  const id = useId();
  return (
    <div className="flex items-start justify-between gap-3 pt-1">
      <div className="min-w-0">
        <Label id={id}>{t("spending:subscriptions.varies")}</Label>
        <p id={`${id}-hint`} className="text-muted-foreground mt-0.5 text-xs">
          {t("spending:subscriptions.variesHint")}
        </p>
      </div>
      <Switch
        size="sm"
        checked={checked}
        onCheckedChange={onChange}
        disabled={disabled}
        aria-labelledby={id}
        aria-describedby={`${id}-hint`}
      />
    </div>
  );
}

interface CadencePickerProps {
  value: SubscriptionCadence;
  onChange: (cadence: SubscriptionCadence) => void;
  /** The id of the label that names it. */
  labelledBy: string;
}

/** How often a recurring payment comes, one of the cadences detection knows. */
export function CadencePicker({ value, onChange, labelledBy }: CadencePickerProps) {
  const text = useSubscriptionText();
  return (
    <RadioGroup
      value={value}
      onValueChange={(next) => onChange(next as SubscriptionCadence)}
      aria-labelledby={labelledBy}
      className="grid gap-2"
    >
      {CADENCES.map((option) => (
        <label
          key={option}
          className={cn(
            "hover:bg-muted/40 flex cursor-pointer items-center gap-3 rounded-md border px-3 py-2 text-sm transition-colors",
            value === option && "border-foreground/40 bg-muted/40",
          )}
        >
          <RadioGroupItem value={option} />
          {text.schedule({ cadence: option, nextDate: null })}
        </label>
      ))}
    </RadioGroup>
  );
}
