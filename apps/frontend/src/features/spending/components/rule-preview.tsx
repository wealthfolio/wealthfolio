import { useId } from "react";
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
  // The form keeps both IDs in one field.
  const [taxonomyId, categoryId] = values.categoryId?.split(":") ?? [];
  return {
    name: values.name,
    pattern: matchesPayee ? "" : values.pattern,
    matchType: values.matchType,
    payeeId: matchesPayee ? null : id(values.payee),
    matchPayeeId,
    taxonomyId: taxonomyId || null,
    categoryId: categoryId || null,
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
  const headingId = useId();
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
      <p id={headingId} className="text-xs font-medium">
        {data.matchCount > 0
          ? t("spending:rules.previewMatches", { count: data.matchCount })
          : t("spending:rules.previewNoMatches")}
      </p>
      {data.otherPayeeCount > 0 && (
        <p className="text-muted-foreground text-xs">
          {t("spending:rules.previewOtherPayee", { count: data.otherPayeeCount })}
        </p>
      )}
      {data.uncategorizedCount > 0 && (
        <p className="text-muted-foreground text-xs">
          {t("spending:rules.previewUncategorized", { count: data.uncategorizedCount })}
        </p>
      )}
      {data.examples.length > 0 && (
        // A table, so the dates, texts and amounts line up in columns.
        <table aria-labelledby={headingId} className="w-full text-xs">
          <tbody className="divide-y">
            {data.examples.map((row) => (
              <tr key={row.activityId}>
                <td className="text-muted-foreground py-1.5 pe-3 whitespace-nowrap tabular-nums">
                  {formatDate(row.date)}
                </td>
                {/* `max-w-0!` lets this column truncate instead of widening the
                    table. globals.css caps every element at `100vw` below
                    1024px from outside a cascade layer, beating plain `max-w-0`. */}
                <td className="w-full max-w-0! py-1.5">
                  <code dir="auto" className="block truncate font-mono">
                    {row.text ?? "—"}
                  </code>
                </td>
                <td className="py-1.5 ps-3 text-end whitespace-nowrap tabular-nums">
                  {row.amount !== null && (
                    <AmountDisplay
                      value={Math.abs(row.amount)}
                      currency={row.currency}
                      isHidden={isBalanceHidden}
                    />
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}
