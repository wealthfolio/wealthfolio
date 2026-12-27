import { createContext, useContext, useRef, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Icons,
} from "@wealthfolio/ui";

import { QueryKeys } from "@/lib/query-keys";
import { cn } from "@/lib/utils";

import { getPayeesMatching, listPayees } from "../adapters/payees";
import {
  createCategorizationRule,
  listCategorizationRules,
  previewCategorizationRuleCounts,
} from "../adapters/rules";
import { usePayeeIndex } from "../hooks/use-payees";
import { indexPayees } from "../lib/payee";
import type { NewCategorizationRule, RulePreview } from "../types/rule";
import { PayeeAvatar } from "./payee-avatar";
import { SelectionCheckbox } from "@/components/selection-checkbox";

/** A "contains" rule suggested for a payee, from the words its bank texts share. */
export interface SuggestedPayeeRule {
  payeeId: string;
  pattern: string;
  /** The payee came from texts that say money was moved: it may be the user's own account. */
  transfer: boolean;
}

/** Whether a rule sets the payee now. A rule may name a payee merged into the one it sets. */
async function readPayeesWithRule(): Promise<(payeeId: string) => boolean> {
  const [rules, payees] = await Promise.all([listCategorizationRules(), listPayees()]);
  const index = indexPayees(payees);
  const shown = (payeeId: string) => index.get(payeeId)?.id ?? payeeId;
  const withRule = new Set(rules.flatMap((rule) => (rule.payeeId ? [shown(rule.payeeId)] : [])));
  return (payeeId) => withRule.has(shown(payeeId));
}

/**
 * The rules to suggest for these payees: the one their sheet suggests, for
 * each payee no rule sets yet.
 */
export async function findSuggestedPayeeRules(
  payees: { payeeId: string; transfer: boolean }[],
): Promise<SuggestedPayeeRule[]> {
  const ids = [...new Set(payees.map(({ payeeId }) => payeeId))];
  if (ids.length === 0) return [];
  const transfers = new Set(
    payees.filter(({ transfer }) => transfer).map(({ payeeId }) => payeeId),
  );
  const [matching, hasRule] = await Promise.all([getPayeesMatching(ids), readPayeesWithRule()]);
  return ids.flatMap((payeeId) => {
    const pattern = matching[payeeId]?.suggestedPattern;
    return pattern && !hasRule(payeeId)
      ? [{ payeeId, pattern, transfer: transfers.has(payeeId) }]
      : [];
  });
}

/** Rules one preview request reads at most, as the server allows. */
const PREVIEW_BATCH = 1_000;

/** The rule a suggestion describes: it sets the payee, and no category. */
function suggestedRule(
  { payeeId, pattern }: SuggestedPayeeRule,
  name: string,
): NewCategorizationRule {
  return {
    name,
    pattern,
    matchType: "contains",
    payeeId,
    matchPayeeId: null,
    taxonomyId: null,
    categoryId: null,
    activityType: null,
    amountOp: null,
    amountValue: null,
    amountValue2: null,
    priority: 0,
    isGlobal: true,
    accountId: null,
  };
}

/** What to do when the review closes without creating a rule. */
interface SuggestedPayeeRulesOptions {
  onSkip?: () => void;
}

const SuggestedPayeeRulesContext = createContext<
  ((suggestions: SuggestedPayeeRule[], options?: SuggestedPayeeRulesOptions) => void) | null
>(null);

/** Opens the review of suggested rules; null outside the provider. */
export function useOpenSuggestedPayeeRules() {
  return useContext(SuggestedPayeeRulesContext);
}

/**
 * Holds the review of suggested rules, so it outlives what opened it: the
 * payee suggestions it follows are gone once they are accepted.
 */
export function SuggestedPayeeRulesProvider({ children }: { children: ReactNode }) {
  const [review, setReview] = useState<{
    suggestions: SuggestedPayeeRule[];
    options?: SuggestedPayeeRulesOptions;
  } | null>(null);
  const open = (suggestions: SuggestedPayeeRule[], options?: SuggestedPayeeRulesOptions) =>
    setReview({ suggestions, options });
  return (
    <SuggestedPayeeRulesContext.Provider value={open}>
      {children}
      {review && (
        <SuggestedPayeeRulesDialog
          suggestions={review.suggestions}
          onClose={(mayHaveCreated) => {
            setReview(null);
            if (!mayHaveCreated) review.options?.onSkip?.();
          }}
        />
      )}
    </SuggestedPayeeRulesContext.Provider>
  );
}

/**
 * One row per suggested rule: the rule and what it would match. A row starts
 * ticked only when none of its matches shows another payee or has none yet,
 * so not when its preview failed, and never for a payee found from transfer
 * texts. A payee that a rule sets by then is left out. Nothing is created
 * before the user confirms. `onClose` says whether a rule may have been created: one sent
 * counts, as a request that fails or times out may still have saved it.
 */
export function SuggestedPayeeRulesDialog({
  suggestions,
  onClose,
}: {
  suggestions: SuggestedPayeeRule[];
  onClose: (mayHaveCreated: boolean) => void;
}) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const payees = usePayeeIndex();
  const rows = suggestions.map((suggestion) => {
    const payee = payees?.get(suggestion.payeeId);
    return {
      suggestion,
      payee,
      rule: suggestedRule(suggestion, payee?.name ?? suggestion.pattern),
    };
  });
  const rules = rows.map(({ rule }) => rule);
  // One request reads the transactions once for every rule. Dropped when the
  // dialog closes: reopened later, the rules may match other transactions.
  // Also read again once rules are created, so a payee that a rule sets by
  // now is left out rather than given a second rule.
  const previews = useQuery({
    queryKey: [QueryKeys.SPENDING_RULES, "preview-counts", JSON.stringify(rules)],
    gcTime: 0,
    queryFn: async () => {
      const hasRule = await readPayeesWithRule();
      const open = rows.filter(({ suggestion }) => !hasRule(suggestion.payeeId));
      const counts = new Map<string, RulePreview>();
      for (let start = 0; start < open.length; start += PREVIEW_BATCH) {
        const batch = open.slice(start, start + PREVIEW_BATCH);
        const found = await previewCategorizationRuleCounts(batch.map(({ rule }) => rule));
        batch.forEach(({ suggestion }, index) => counts.set(suggestion.payeeId, found[index]));
      }
      return counts;
    },
  });
  const shown = previews.data
    ? rows.filter(({ suggestion }) => previews.data.has(suggestion.payeeId))
    : rows;
  // Only what the user ticked or unticked; the rest follows its preview.
  const [choices, setChoices] = useState(() => new Map<string, boolean>());
  const ticked = ({ suggestion }: (typeof rows)[number]) => {
    const preview = previews.data?.get(suggestion.payeeId);
    return (
      choices.get(suggestion.payeeId) ??
      (!suggestion.transfer && preview?.otherPayeeCount === 0 && preview.withoutPayeeCount === 0)
    );
  };
  const chosen = shown.filter(ticked);
  const sent = useRef(false);
  const close = () => onClose(sent.current);

  const create = useMutation({
    mutationFn: async () => {
      for (const { rule } of chosen) {
        sent.current = true;
        await createCategorizationRule(rule);
      }
    },
    onSuccess: () => {
      toast.success(t("spending:suggestedPayeeRules.created", { count: chosen.length }));
      close();
    },
    onError: () => toast.error(t("common:notifications.failed_to_create_rule")),
    // Also after a failure: the rules created before it stay.
    onSettled: () => queryClient.invalidateQueries({ queryKey: [QueryKeys.SPENDING_RULES] }),
  });

  return (
    <Dialog open onOpenChange={(open) => !open && !create.isPending && close()}>
      <DialogContent className="flex max-h-[90dvh] flex-col sm:max-w-xl">
        <DialogHeader className="shrink-0">
          <DialogTitle>{t("spending:suggestedPayeeRules.title")}</DialogTitle>
          <DialogDescription>{t("spending:suggestedPayeeRules.description")}</DialogDescription>
        </DialogHeader>
        <ul className="divide-border min-h-0 flex-1 divide-y overflow-y-auto rounded-lg border">
          {shown.map((row) => {
            const { suggestion, payee, rule } = row;
            const preview = previews.data?.get(suggestion.payeeId);
            const included = ticked(row);
            return (
              <li key={suggestion.payeeId} className="flex items-start gap-3 px-4 py-2.5">
                <SelectionCheckbox
                  className="mt-1.5"
                  checked={included}
                  onCheckedChange={(on) =>
                    setChoices((current) => new Map(current).set(suggestion.payeeId, on))
                  }
                  aria-label={t("spending:suggestedPayeeRules.include", { name: rule.name })}
                />
                <div
                  className={cn(
                    "flex min-w-0 flex-1 items-start gap-3 transition-opacity",
                    !included && "opacity-50",
                  )}
                >
                  <PayeeAvatar payee={payee ?? { name: rule.name }} className="size-8 shrink-0" />
                  <div className="min-w-0 flex-1 space-y-0.5">
                    <p className="truncate text-sm font-medium rtl:text-right" dir="auto">
                      {rule.name}
                    </p>
                    <p className="text-muted-foreground text-xs">
                      {t("spending:suggestedPayeeRules.rule", { pattern: suggestion.pattern })}
                    </p>
                    <p className="text-muted-foreground text-xs">
                      {previews.isError
                        ? t("spending:suggestedPayeeRules.previewFailed")
                        : !preview
                          ? "…"
                          : preview.matchCount > 0
                            ? t("spending:rules.previewMatches", { count: preview.matchCount })
                            : t("spending:rules.previewNoMatches")}
                    </p>
                    {preview && preview.otherPayeeCount > 0 && (
                      <PreviewWarning>
                        {t("spending:rules.previewOtherPayee", {
                          count: preview.otherPayeeCount,
                        })}
                      </PreviewWarning>
                    )}
                    {preview && preview.withoutPayeeCount > 0 && (
                      <PreviewWarning>
                        {t("spending:suggestedPayeeRules.withoutPayee", {
                          count: preview.withoutPayeeCount,
                        })}
                      </PreviewWarning>
                    )}
                  </div>
                </div>
              </li>
            );
          })}
        </ul>
        <DialogFooter className="shrink-0">
          <Button variant="outline" disabled={create.isPending} onClick={close}>
            {t("common:cancel")}
          </Button>
          <Button
            disabled={create.isPending || previews.isFetching || chosen.length === 0}
            onClick={() => create.mutate()}
          >
            {t("spending:suggestedPayeeRules.create", { count: chosen.length })}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function PreviewWarning({ children }: { children: ReactNode }) {
  return (
    <p className="text-warning flex items-start gap-1 text-xs">
      <Icons.AlertTriangle className="mt-0.5 size-3 shrink-0" aria-hidden="true" />
      {children}
    </p>
  );
}
