import { useState } from "react";
import { useTranslation } from "react-i18next";

import { Button, Icons } from "@wealthfolio/ui";

import {
  useCategorizationRuleMutations,
  useCategorizationRules,
} from "../hooks/use-categorization-rules";
import { useCreatePayee, usePayeeIndex } from "../hooks/use-payees";
import { useRuleFormOptions } from "../hooks/use-rule-form-options";
import type { Payee } from "../types/payee";
import type { CategorizationRule } from "../types/rule";
import { RuleEditModal } from "./rule-edit-modal";
import { ruleFromForm } from "./rule-form";
import { RuleItem } from "./rule-item";

/** A rule that sets a payee sets no category. */
const NO_CATEGORIES = {};

/**
 * The rules that set this payee on transactions whose text matches. They
 * live here rather than with the rules that set categories.
 */
export function PayeeMatchingRules({ payee }: { payee: Payee }) {
  const { t } = useTranslation();
  const { data: rules = [], isError } = useCategorizationRules();
  const payees = usePayeeIndex();
  const { accountMeta } = useRuleFormOptions();
  const { remove } = useCategorizationRuleMutations();
  // A rule to edit, null for a new one, undefined when the form is closed.
  const [editing, setEditing] = useState<CategorizationRule | null>();
  // A rule may name a payee merged into this one.
  const matching = rules.filter(
    (rule) => rule.payeeId && payees?.get(rule.payeeId)?.id === payee.id,
  );

  return (
    <section className="space-y-2 border-t pt-5">
      <div className="flex items-center justify-between gap-2">
        <h3 className="text-sm font-medium">{t("spending:payees.matching")}</h3>
        <Button type="button" variant="outline" size="sm" onClick={() => setEditing(null)}>
          <Icons.Plus className="me-1.5 h-3.5 w-3.5" aria-hidden="true" />
          {t("spending:payees.addMatchingRule")}
        </Button>
      </div>
      {isError ? (
        <p className="text-muted-foreground text-xs">{t("settings:spending.rules.load_error")}</p>
      ) : matching.length === 0 ? (
        <p className="text-muted-foreground text-xs">{t("spending:payees.matchingEmpty")}</p>
      ) : (
        <div className="divide-y rounded-md border">
          {matching.map((rule) => (
            <RuleItem
              key={rule.id}
              rule={rule}
              categoryMeta={NO_CATEGORIES}
              accountMeta={accountMeta}
              onEdit={setEditing}
              onDelete={(rule) => remove.mutate(rule.id)}
            />
          ))}
        </div>
      )}
      {editing !== undefined && (
        <MatchingRuleForm
          payee={payee}
          rule={editing ?? undefined}
          onClose={() => setEditing(undefined)}
        />
      )}
    </section>
  );
}

/** The rule form for a rule that sets this payee, new or saved. */
function MatchingRuleForm({
  payee,
  rule,
  onClose,
}: {
  payee: Payee;
  rule?: CategorizationRule;
  onClose: () => void;
}) {
  const { categoryOptions, accountOptions } = useRuleFormOptions();
  const { create, update } = useCategorizationRuleMutations();
  const createPayee = useCreatePayee();
  // The payee sheet around it is a form too, and React sends the rule form's
  // submit up to it through the dialog's portal.
  return (
    <div className="contents" onSubmit={(event) => event.stopPropagation()}>
      <RuleEditModal
        open
        onClose={onClose}
        rule={rule}
        // They would replace a saved rule's own values.
        initialValues={rule ? undefined : { name: payee.name, payee: { id: payee.id } }}
        categoryOptions={categoryOptions}
        accountOptions={accountOptions}
        onSave={async (values) => {
          try {
            const saved = await ruleFromForm(values, createPayee.mutateAsync);
            if (rule) await update.mutateAsync({ id: rule.id, patch: saved });
            else await create.mutateAsync(saved);
            onClose();
          } catch {
            // The mutation reports the error; the rule stays open to try again.
          }
        }}
        isLoading={create.isPending || update.isPending || createPayee.isPending}
      />
    </div>
  );
}
