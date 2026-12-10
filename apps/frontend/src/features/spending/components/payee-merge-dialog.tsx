import { useId, useState } from "react";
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
  Label,
} from "@wealthfolio/ui";

import { useCategorizationRules } from "../hooks/use-categorization-rules";
import { usePayeeIndex, usePayeeMutations } from "../hooks/use-payees";
import { rulesOfPayee } from "../lib/payee";
import type { Payee, PayeeValue } from "../types/payee";
import { PayeeField } from "./payee-picker";

interface PayeeMergeDialogProps {
  payee: Payee;
  /** The payee first chosen to merge into. */
  targetId?: string;
  onClose: () => void;
  onMerged: () => void;
}

/** Merges a payee into another. */
export function PayeeMergeDialog({ payee, targetId, onClose, onMerged }: PayeeMergeDialogProps) {
  const { t } = useTranslation();
  const fieldId = useId();
  const index = usePayeeIndex();
  const { merge } = usePayeeMutations();
  const [value, setValue] = useState<PayeeValue | null>(targetId ? { id: targetId } : null);
  const target = value && "id" in value ? index?.get(value.id) : undefined;
  // A "payee is" rule of the payee merged away then also categorizes the
  // other payee's transactions.
  const { data: rules = [] } = useCategorizationRules();
  const movedRules = rulesOfPayee(rules, payee);

  const confirm = async () => {
    if (!target) return;
    try {
      await merge.mutateAsync({ id: payee.id, targetId: target.id });
      toast.success(t("spending:payees.merged", { name: payee.name, target: target.name }));
      onMerged();
    } catch {
      // The mutation reports the error; the dialog stays open to try again.
    }
  };

  return (
    <AlertDialog open onOpenChange={(open) => !open && !merge.isPending && onClose()}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>
            {t("spending:payees.mergeTitle", { name: payee.name })}
          </AlertDialogTitle>
          <AlertDialogDescription render={<div className="space-y-2" />}>
            <p>{t("spending:payees.mergeDescription", { name: payee.name })}</p>
            {movedRules.length > 0 && (
              <>
                <p>{t("spending:payees.mergeRules")}</p>
                <ul className="list-disc ps-5">
                  {movedRules.map((rule) => (
                    <li key={rule.id} dir="auto">
                      {rule.name}
                    </li>
                  ))}
                </ul>
              </>
            )}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <div className="space-y-2">
          <Label id={fieldId}>{t("spending:payees.mergeInto")}</Label>
          <PayeeField
            value={value}
            onChange={setValue}
            excludedId={payee.id}
            canClear={false}
            aria-labelledby={fieldId}
          />
        </div>
        <AlertDialogFooter>
          <Button variant="outline" disabled={merge.isPending} onClick={onClose}>
            {t("common:cancel")}
          </Button>
          <Button disabled={merge.isPending || !target} onClick={confirm}>
            {t("spending:payees.merge")}
          </Button>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
