import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

import {
  Button,
  Label,
  MoneyInput,
  Sheet,
  SheetContent,
  SheetFooter,
  SheetHeader,
  SheetTitle,
} from "@wealthfolio/ui";

import { useSubscriptionMutations } from "../hooks/use-subscriptions";
import { useSubscriptionText } from "../hooks/use-subscription-text";
import type { SubscriptionView, UpdateSubscription } from "../types/subscription";
import { PayeeAvatar } from "./payee-avatar";

interface SubscriptionSheetProps {
  subscription: SubscriptionView;
  onClose: () => void;
}

/** What a saved subscription expects, and what can be changed about it. */
export function SubscriptionSheet({ subscription, onClose }: SubscriptionSheetProps) {
  const { t } = useTranslation();
  const id = useId();
  const text = useSubscriptionText();
  const { update, merge } = useSubscriptionMutations();
  const pending = update.isPending || merge.isPending;
  const { payee, currency, status, expectedAmount, lastPayment, newAmount } = subscription;
  // Until it is edited, the saved amount is shown, also when it changes
  // elsewhere meanwhile.
  const [edited, setEdited] = useState<{ amount?: number }>();
  const amount = edited ? edited.amount : expectedAmount;
  const canSave = !pending && amount !== undefined && amount > 0 && amount !== expectedAmount;

  const save = async (patch: UpdateSubscription) => {
    try {
      await update.mutateAsync({ id: subscription.id, patch });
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
  return (
    <Sheet open onOpenChange={(open) => !open && !pending && onClose()}>
      <SheetContent className="flex w-full flex-col gap-0 overflow-hidden p-0 sm:max-w-md">
        <SheetHeader className="border-b px-6 py-5">
          <SheetTitle className="flex min-w-0 items-center gap-3 pe-8">
            <PayeeAvatar payee={payee} className="size-10" />
            <span dir="auto" className="min-w-0 truncate">
              {payee.name}
            </span>
          </SheetTitle>
        </SheetHeader>
        <form
          className="flex min-h-0 flex-1 flex-col"
          onSubmit={(event) => {
            event.preventDefault();
            if (canSave) void save({ expectedAmount: amount });
          }}
        >
          <div className="min-h-0 flex-1 space-y-5 overflow-y-auto px-6 py-5">
            <section className="space-y-1">
              <p className="text-sm font-medium">{text.schedule(subscription)}</p>
              {lastPayment && (
                <p className={note}>
                  {t("spending:subscriptions.lastPayment", {
                    amount: text.money(lastPayment.amount, currency),
                    date: text.date(lastPayment.date),
                  })}
                </p>
              )}
              {text.late(subscription) && <p className={note}>{text.late(subscription)}</p>}
              <Link
                to={`/activities?tab=spending&payees=${payee.id}`}
                className="text-foreground inline-block pt-1 text-xs font-medium underline-offset-4 hover:underline"
              >
                {t("spending:payees.openTransactions")}
              </Link>
            </section>

            <section className="space-y-2">
              <Label htmlFor={`${id}-amount`}>
                {t("spending:subscriptions.expectedAmount", { currency })}
              </Label>
              <MoneyInput
                id={`${id}-amount`}
                value={amount}
                onValueChange={(value, isUserEdit) => {
                  if (isUserEdit) setEdited({ amount: value });
                }}
                disabled={pending}
              />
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
                    {t("spending:subscriptions.useAmount", {
                      amount: text.money(newAmount, currency),
                    })}
                  </Button>
                </div>
              )}
            </section>

            {subscription.duplicateIds.length > 0 && (
              <section className="flex flex-wrap items-center justify-between gap-2">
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
              </section>
            )}

            <section className="space-y-2 border-t pt-5">
              <div className="flex flex-wrap gap-2">
                {status === "active" ? (
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={pending}
                    onClick={() => save({ status: "paused" })}
                  >
                    {t("spending:subscriptions.pause")}
                  </Button>
                ) : (
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={pending}
                    onClick={() => save({ status: "active" })}
                  >
                    {t("spending:subscriptions.resume")}
                  </Button>
                )}
                {status !== "cancelled" && (
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={pending}
                    onClick={() => save({ status: "cancelled" })}
                  >
                    {t("spending:subscriptions.markCancelled")}
                  </Button>
                )}
              </div>
              <p className="text-muted-foreground text-xs">
                {t("spending:subscriptions.onlyHere")}
              </p>
            </section>
          </div>
          <SheetFooter className="border-t px-6 py-4">
            <Button type="button" variant="outline" disabled={pending} onClick={onClose}>
              {t("common:close")}
            </Button>
            <Button type="submit" disabled={!canSave}>
              {t("common:save")}
            </Button>
          </SheetFooter>
        </form>
      </SheetContent>
    </Sheet>
  );
}
