import { useState } from "react";
import { useTranslation } from "react-i18next";

import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import {} from "@/lib/utils";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  useAmountFormatting,
} from "@wealthfolio/ui";

export interface DeletePreview {
  activityType: string;
  amount: string | null;
  currency: string;
}

interface DeleteTransactionsDialogProps {
  open: boolean;
  count: number;
  preview?: DeletePreview;
  /** Said after the question, such as what else is deleted with them. */
  note?: string;
  /** Said in place of "cannot be undone", when some of them can be restored. */
  restoreNote?: string;
  onConfirm: () => void;
  onCancel: () => void;
  isPending?: boolean;
}

export function DeleteTransactionsDialog({
  open,
  onConfirm,
  onCancel,
  isPending,
  ...current
}: DeleteTransactionsDialogProps) {
  // Deleting empties the selection the dialog counts, so while it closes it keeps
  // what it asked about.
  const [asked, setAsked] = useState(current);
  if (
    open &&
    (asked.count !== current.count ||
      asked.preview !== current.preview ||
      asked.note !== current.note ||
      asked.restoreNote !== current.restoreNote)
  )
    setAsked(current);
  const { count, preview, note, restoreNote } = open ? current : asked;
  const formatting = useAmountFormatting();
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  const previewAmount = isBalanceHidden
    ? "••••"
    : formatting.formatAmount(parseFloat(preview?.amount ?? "0") || 0, preview?.currency ?? "USD");
  const message =
    count === 1 && preview
      ? t("spending:transactions.deleteConfirmSingle", {
          type: preview.activityType.toLowerCase(),
          amount: previewAmount,
        })
      : t("spending:transactions.deleteConfirmMany", { count });
  const messageWithNote = note ? `${message} ${note}` : message;

  return (
    <AlertDialog open={open} onOpenChange={(o) => !o && onCancel()}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{t("spending:transactions.deleteTitle", { count })}</AlertDialogTitle>
          <AlertDialogDescription>
            {restoreNote
              ? `${messageWithNote} ${restoreNote}`
              : t("spending:transactions.deleteMessageWithUndo", { message: messageWithNote })}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel disabled={isPending}>{t("common:cancel")}</AlertDialogCancel>
          <AlertDialogAction onClick={onConfirm} disabled={isPending} variant="destructive">
            {t("common:delete")}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
