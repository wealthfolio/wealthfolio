import { useState } from "react";
import { useTranslation } from "react-i18next";

import { Button, Icons } from "@wealthfolio/ui";

import {
  useCategorizationRuleMutations,
  useCategorizationRules,
} from "../hooks/use-categorization-rules";
import { useCreatePayee, usePayeeIndex, usePayeeMatching } from "../hooks/use-payees";
import { useRuleFormOptions } from "../hooks/use-rule-form-options";
import type { Payee } from "../types/payee";
import type { CategorizationRule } from "../types/rule";
import { RuleEditModal } from "./rule-edit-modal";
import { ruleFromForm } from "./rule-form";
import { RuleItem } from "./rule-item";

/** A rule that sets a payee sets no category. */
const NO_CATEGORIES = {};

/** Bank texts listed before the rest are counted. */
const SHOWN_TEXTS = 5;

/**
 * What finds this payee for a new transaction: the bank texts its history
 * resolves to it, then the rules that set it on transactions whose text
 * matches. The rules live here rather than with the rules that set
 * categories.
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
      <PayeeBankTexts payeeId={payee.id} />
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

/** The bank texts that find this payee; nothing until they load. */
function PayeeBankTexts({ payeeId }: { payeeId: string }) {
  const { t } = useTranslation();
  const { data } = usePayeeMatching(payeeId);
  if (!data) return null;
  const shown = data.texts.slice(0, SHOWN_TEXTS);
  const hidden = data.texts.length - shown.length;
  return (
    <div className="space-y-2">
      <p className="text-muted-foreground text-xs">
        {shown.length > 0
          ? t("spending:payees.matchingTexts")
          : t("spending:payees.matchingNoTexts")}
      </p>
      {shown.length > 0 && (
        <ul className="divide-y rounded-md border">
          {shown.map(({ text, transactionCount }) => (
            <li key={text} className="flex items-center justify-between gap-3 px-3 py-2 text-xs">
              <code dir="auto" className="min-w-0 truncate font-mono">
                {text}
              </code>
              <span className="text-muted-foreground shrink-0">
                {t("spending:payees.transactionCount", { count: transactionCount })}
              </span>
            </li>
          ))}
          {hidden > 0 && (
            <li className="text-muted-foreground px-3 py-2 text-xs">
              {t("spending:payees.moreTexts", { count: hidden })}
            </li>
          )}
        </ul>
      )}
    </div>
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
