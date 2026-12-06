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
import type { RuleMatchType } from "../types/rule";
import { RuleEditModal } from "./rule-edit-modal";
import { ruleFromForm } from "./rule-form";

const MATCH_LABEL_KEYS: Record<RuleMatchType, string> = {
  contains: "spending:rules.matchContains",
  starts_with: "spending:rules.matchStartsWith",
  exact: "spending:rules.matchExact",
  regex: "spending:rules.matchRegex",
  payee: "spending:rules.matchPayee",
};

/**
 * The rules that set this payee on transactions whose text matches. They
 * live here rather than with the rules that set categories.
 */
export function PayeeMatchingRules({ payee }: { payee: Payee }) {
  const { t } = useTranslation();
  const { data: rules = [], isError } = useCategorizationRules();
  const payees = usePayeeIndex();
  const { remove } = useCategorizationRuleMutations();
  const [adding, setAdding] = useState(false);
  // A rule may name a payee merged into this one.
  const matching = rules.filter(
    (rule) => rule.payeeId && payees?.get(rule.payeeId)?.id === payee.id,
  );

  return (
    <section className="space-y-2 border-t pt-5">
      <div className="flex items-center justify-between gap-2">
        <h3 className="text-sm font-medium">{t("spending:payees.matching")}</h3>
        <Button type="button" variant="outline" size="sm" onClick={() => setAdding(true)}>
          <Icons.Plus className="me-1.5 h-3.5 w-3.5" aria-hidden="true" />
          {t("spending:payees.addMatchingRule")}
        </Button>
      </div>
      {isError ? (
        <p className="text-muted-foreground text-xs">{t("settings:spending.rules.load_error")}</p>
      ) : matching.length === 0 ? (
        <p className="text-muted-foreground text-xs">{t("spending:payees.matchingEmpty")}</p>
      ) : (
        <ul className="divide-y rounded-md border">
          {matching.map((rule) => (
            <li key={rule.id} className="flex items-center gap-2 py-1 ps-3 pe-1 text-sm">
              <span className="text-muted-foreground shrink-0 text-xs">
                {t(MATCH_LABEL_KEYS[rule.matchType])}
              </span>
              <span dir="auto" className="min-w-0 flex-1 truncate font-mono text-xs">
                {rule.pattern}
              </span>
              <Button
                type="button"
                variant="ghost"
                size="icon"
                className="size-7 shrink-0"
                aria-label={t("spending:payees.removeMatchingRule", { pattern: rule.pattern })}
                disabled={remove.isPending}
                onClick={() => remove.mutate(rule.id)}
              >
                <Icons.Trash className="h-3.5 w-3.5" aria-hidden="true" />
              </Button>
            </li>
          ))}
        </ul>
      )}
      {adding && <NewMatchingRule payee={payee} onClose={() => setAdding(false)} />}
    </section>
  );
}

/** The rule form for a new rule that sets this payee and no category. */
function NewMatchingRule({ payee, onClose }: { payee: Payee; onClose: () => void }) {
  const { categoryOptions, accountOptions } = useRuleFormOptions();
  const { create } = useCategorizationRuleMutations();
  const createPayee = useCreatePayee();
  // The payee sheet around it is a form too, and React sends the rule form's
  // submit up to it through the dialog's portal.
  return (
    <div className="contents" onSubmit={(event) => event.stopPropagation()}>
      <RuleEditModal
        open
        onClose={onClose}
        initialValues={{ name: payee.name, payee: { id: payee.id } }}
        categoryOptions={categoryOptions}
        accountOptions={accountOptions}
        onSave={async (values) => {
          try {
            await create.mutateAsync(await ruleFromForm(values, createPayee.mutateAsync));
            onClose();
          } catch {
            // The mutation reports the error; the rule stays open to try again.
          }
        }}
        isLoading={create.isPending || createPayee.isPending}
      />
    </div>
  );
}
