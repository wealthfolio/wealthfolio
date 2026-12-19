import { useTranslation } from "react-i18next";

import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@wealthfolio/ui";

import {
  RuleForm,
  setsPayee,
  type RuleFormAccountOption,
  type RuleFormCategoryOption,
  type RuleFormValues,
} from "./rule-form";
import type { CategorizationRule } from "../types/rule";

interface RuleEditModalProps {
  open: boolean;
  onClose: () => void;
  rule?: CategorizationRule;
  /** What a new rule starts with. */
  initialValues?: Partial<RuleFormValues>;
  categoryOptions: RuleFormCategoryOption[];
  accountOptions: RuleFormAccountOption[];
  onSave: (values: RuleFormValues) => void;
  isLoading?: boolean;
}

export function RuleEditModal({
  open,
  onClose,
  rule,
  initialValues,
  categoryOptions,
  accountOptions,
  onSave,
  isLoading,
}: RuleEditModalProps) {
  const { t } = useTranslation();
  const forPayee = setsPayee(rule, initialValues);
  return (
    <Dialog open={open} onOpenChange={(isOpen) => !isOpen && onClose()}>
      <DialogContent className="sm:max-w-160">
        <DialogHeader>
          <DialogTitle>
            {rule ? t("spending:rules.editTitle") : t("spending:rules.addTitle")}
          </DialogTitle>
          <DialogDescription>
            {forPayee
              ? t("spending:payees.matchingDescription")
              : t("spending:rules.editDescription")}
          </DialogDescription>
        </DialogHeader>
        <RuleForm
          rule={rule}
          initialValues={initialValues}
          categoryOptions={categoryOptions}
          accountOptions={accountOptions}
          onSubmit={onSave}
          onCancel={onClose}
          isLoading={isLoading}
        />
      </DialogContent>
    </Dialog>
  );
}
