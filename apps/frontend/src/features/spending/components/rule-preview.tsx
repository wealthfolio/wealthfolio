import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { useWatch, type Control } from "react-hook-form";

import { AmountDisplay, useBalancePrivacy, useDateFormatting } from "@wealthfolio/ui";

import { useDebouncedValue } from "@/hooks/use-debounced-value";
import { QueryKeys } from "@/lib/query-keys";

import { previewCategorizationRule } from "../adapters/rules";
import type { NewCategorizationRule } from "../types/rule";
import { ruleAmountPayload, type RuleFormValues } from "./rule-form";

/** Wait this long after the last change before asking again. */
const PREVIEW_DELAY_MS = 300;

/**
 * The rule the form describes, as far as matching goes. A payee typed as a
 * new name is not created for it, so it is sent as none.
 */
function previewDraft(values: RuleFormValues): NewCategorizationRule | null {
  const matchesPayee = values.matchType === "payee";
  const id = (value: RuleFormValues["payee"]) => (value && "id" in value ? value.id : null);
  const matchPayeeId = matchesPayee ? id(values.matchPayee) : null;
  if (matchesPayee ? !matchPayeeId : !values.pattern.trim()) return null;
  return {
    name: values.name,
    pattern: matchesPayee ? "" : values.pattern,
    matchType: values.matchType,
    payeeId: matchesPayee ? null : id(values.payee),
    matchPayeeId,
    activityType: values.activityType || null,
    ...ruleAmountPayload(values),
    priority: values.priority,
    isGlobal: values.accountId === null,
    accountId: values.accountId,
  };
}

/**
 * Which of the user's transactions the rule in the form would match, so a
 * pattern is not saved blind. It follows the form as it changes.
 */
export function RulePreview({ control }: { control: Control<RuleFormValues> }) {
  const { t } = useTranslation();
  const { formatDate } = useDateFormatting();
  const { isBalanceHidden } = useBalancePrivacy();
  const values = useWatch({ control }) as RuleFormValues;
  // Text, so an unchanged rule is the same value from one render to the next.
  const key = useDebouncedValue(JSON.stringify(previewDraft(values)), PREVIEW_DELAY_MS);
  const draft = JSON.parse(key) as NewCategorizationRule | null;
  const { data } = useQuery({
    queryKey: [QueryKeys.SPENDING_RULES, "preview", key],
    queryFn: () => previewCategorizationRule(draft!),
    enabled: draft !== null,
    // The last answer stays while the next one loads.
    placeholderData: (previous) => previous,
  });
  if (!draft || !data) return null;

  return (
    <section aria-live="polite" className="bg-muted/50 space-y-2 rounded-md border p-3">
      <p className="text-xs font-medium">
        {data.matchCount > 0
          ? t("spending:rules.previewMatches", { count: data.matchCount })
          : t("spending:rules.previewNoMatches")}
      </p>
      {data.otherPayeeCount > 0 && (
        <p className="text-muted-foreground text-xs">
          {t("spending:rules.previewOtherPayee", { count: data.otherPayeeCount })}
        </p>
      )}
      {data.examples.length > 0 && (
        <ul className="divide-y rounded-md border">
          {data.examples.map((row) => (
            <li key={row.activityId} className="flex items-center gap-3 px-3 py-2 text-xs">
              <span className="text-muted-foreground shrink-0 tabular-nums">
                {formatDate(row.date)}
              </span>
              <code dir="auto" className="min-w-0 flex-1 truncate font-mono">
                {row.text ?? "—"}
              </code>
              {row.amount !== null && (
                <span className="shrink-0 tabular-nums">
                  <AmountDisplay
                    value={Math.abs(row.amount)}
                    currency={row.currency}
                    isHidden={isBalanceHidden}
                  />
                </span>
              )}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
