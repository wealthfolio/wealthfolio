import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import {
  AlertDialog,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  Button,
} from "@wealthfolio/ui";

import { useCategorizationRules } from "../hooks/use-categorization-rules";
import { usePayeeMutations } from "../hooks/use-payees";
import type { Payee } from "../types/payee";

interface PayeeDeleteDialogProps {
  payee: Payee;
  onClose: () => void;
  onDeleted: () => void;
}

export function PayeeDeleteDialog({ payee, onClose, onDeleted }: PayeeDeleteDialogProps) {
  const { t } = useTranslation();
  const { remove } = usePayeeMutations();
  const { data: rules = [] } = useCategorizationRules();
  const ids = new Set([payee.id, ...payee.mergedIds]);
  const affectedRules = rules.filter(
    (rule) =>
      (rule.payeeId && ids.has(rule.payeeId)) || (rule.matchPayeeId && ids.has(rule.matchPayeeId)),
  );

  const confirm = async () => {
    try {
      await remove.mutateAsync(payee.id);
      toast.success(t("spending:payees.deleted", { name: payee.name }));
      onDeleted();
    } catch {
      // The mutation reports the error; the dialog stays open to try again.
    }
  };

  return (
    <AlertDialog open onOpenChange={(open) => !open && !remove.isPending && onClose()}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>
            {t("spending:payees.deleteTitle", { name: payee.name })}
          </AlertDialogTitle>
          <AlertDialogDescription render={<div className="space-y-2" />}>
            <p>{t("spending:payees.deleteTransactions")}</p>
            <p>{t("spending:payees.deleteRules")}</p>
            {affectedRules.length > 0 && (
              <ul className="list-disc ps-5">
                {affectedRules.map((rule) => (
                  <li key={rule.id} dir="auto">
                    {rule.name}
                  </li>
                ))}
              </ul>
            )}
            <p>{t("spending:payees.deleteRecurring")}</p>
            {payee.mergedIds.length > 0 && (
              <p>{t("spending:payees.deleteMerged", { count: payee.mergedIds.length })}</p>
            )}
            <p>{t("spending:payees.deleteImports")}</p>
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <Button variant="outline" disabled={remove.isPending} onClick={onClose}>
            {t("common:cancel")}
          </Button>
          <Button variant="destructive" disabled={remove.isPending} onClick={confirm}>
            {t("common:delete")}
          </Button>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
