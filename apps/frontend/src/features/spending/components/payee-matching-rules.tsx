import { useState } from "react";
import { useTranslation } from "react-i18next";

import { Button, Icons } from "@wealthfolio/ui";

import { cn } from "@/lib/utils";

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

/** Bank texts listed until the user asks for the rest. */
const SHOWN_TEXTS = 5;

/**
 * What finds this payee for a new transaction: the bank texts its history
 * resolves to it, then the rules that set it on transactions whose text
 * matches. The rules live here rather than with the rules that set
 * categories.
 */
export function PayeeMatchingRules({ payee }: { payee: Payee }) {
  const { t } = useTranslation();
  const { data: rules = [], isError, isSuccess } = useCategorizationRules();
  const payees = usePayeeIndex();
  const { data: found } = usePayeeMatching(payee.id);
  const { accountMeta } = useRuleFormOptions();
  const { remove } = useCategorizationRuleMutations();
  // A rule to edit, null for a new one, undefined when the form is closed.
  const [editing, setEditing] = useState<CategorizationRule | null>();
  // The pattern a new rule starts with, when it comes from the suggestion.
  const [pattern, setPattern] = useState<string>();
  const [suggestionDismissed, setSuggestionDismissed] = useState(false);
  // A rule may name a payee merged into this one.
  const matching = rules.filter(
    (rule) => rule.payeeId && payees?.get(rule.payeeId)?.id === payee.id,
  );
  // Suggested only while no rule sets the payee: one that does already
  // matches what its history misses, or was chosen over the suggestion.
  const suggested =
    isSuccess && matching.length === 0 && !suggestionDismissed ? found?.suggestedPattern : null;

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
      {found && suggested && (
        <div className="bg-muted/50 space-y-2 rounded-md border p-3">
          <p className="text-xs">
            {found.unmatchedCount > 0
              ? t("spending:payees.suggestedRule", {
                  count: found.unmatchedCount,
                  pattern: suggested,
                })
              : t("spending:payees.suggestedRuleRepeating", { pattern: suggested })}
          </p>
          <ul className="text-muted-foreground space-y-0.5 text-xs">
            {found.unmatchedExamples.map((text) => (
              <li key={text}>
                <code dir="auto" className="block truncate font-mono">
                  {text}
                </code>
              </li>
            ))}
          </ul>
          <div className="flex flex-wrap gap-2">
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => {
                setPattern(suggested);
                setEditing(null);
              }}
            >
              {t("spending:payees.addMatchingRule")}
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              onClick={() => setSuggestionDismissed(true)}
            >
              {t("spending:payees.suggestedRuleDismiss")}
            </Button>
          </div>
        </div>
      )}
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
          pattern={pattern}
          onClose={() => {
            setEditing(undefined);
            setPattern(undefined);
          }}
        />
      )}
    </section>
  );
}

/** The bank texts that find this payee; nothing until they load. */
function PayeeBankTexts({ payeeId }: { payeeId: string }) {
  const { t } = useTranslation();
  const { data } = usePayeeMatching(payeeId);
  const [showsAll, setShowsAll] = useState(false);
  if (!data) return null;
  const shown = showsAll ? data.texts : data.texts.slice(0, SHOWN_TEXTS);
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
              <code dir="auto" className="min-w-0 font-mono break-words rtl:text-right">
                {text}
              </code>
              <span className="text-muted-foreground shrink-0">
                {t("spending:payees.transactionCount", { count: transactionCount })}
              </span>
            </li>
          ))}
          {data.texts.length > SHOWN_TEXTS && (
            <li>
              <button
                type="button"
                aria-expanded={showsAll}
                className="text-muted-foreground hover:bg-muted/40 hover:text-foreground focus-visible:ring-ring flex w-full items-center gap-1 rounded-b-md px-3 py-2 text-start text-xs focus-visible:ring-2 focus-visible:outline-none focus-visible:ring-inset"
                onClick={() => setShowsAll(!showsAll)}
              >
                {showsAll
                  ? t("spending:payees.showFewerTexts")
                  : t("spending:payees.showMoreTexts", {
                      count: data.texts.length - SHOWN_TEXTS,
                    })}
                <Icons.ChevronDown
                  aria-hidden="true"
                  className={cn("size-3 transition-transform", showsAll && "rotate-180")}
                />
              </button>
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
  pattern,
  onClose,
}: {
  payee: Payee;
  rule?: CategorizationRule;
  /** A new rule's "contains" pattern. */
  pattern?: string;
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
        initialValues={
          rule
            ? undefined
            : {
                name: payee.name,
                payee: { id: payee.id },
                ...(pattern && { pattern, matchType: "contains" as const }),
              }
        }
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
