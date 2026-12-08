import { createContext, useContext, useState, type ReactNode } from "react";
import { useMutation, useQueries, useQueryClient } from "@tanstack/react-query";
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
  previewCategorizationRule,
} from "../adapters/rules";
import { usePayeeIndex } from "../hooks/use-payees";
import { indexPayees } from "../lib/payee";
import type { NewCategorizationRule } from "../types/rule";
import { PayeeAvatar } from "./payee-avatar";
import { SelectionCheckbox } from "./selection-checkbox";

/** A "contains" rule offered for a payee whose bank texts keep changing. */
export interface PayeeRuleOffer {
  payeeId: string;
  pattern: string;
}

/**
 * The rules to offer for these payees: the one their sheet offers, for each
 * payee no rule sets yet, as the sheet offers it.
 */
export async function findPayeeRuleOffers(payeeIds: string[]): Promise<PayeeRuleOffer[]> {
  const ids = [...new Set(payeeIds)];
  if (ids.length === 0) return [];
  const [matching, rules, payees] = await Promise.all([
    getPayeesMatching(ids),
    listCategorizationRules(),
    listPayees(),
  ]);
  // A rule may name a payee merged into the one it sets.
  const index = indexPayees(payees);
  const withRule = new Set(
    rules.flatMap((rule) => (rule.payeeId ? [index.get(rule.payeeId)?.id ?? rule.payeeId] : [])),
  );
  return ids.flatMap((payeeId) => {
    const pattern = matching[payeeId]?.suggestedPattern;
    return pattern && !withRule.has(index.get(payeeId)?.id ?? payeeId)
      ? [{ payeeId, pattern }]
      : [];
  });
}

/** The rule an offer describes: it sets the payee, and no category. */
function offeredRule({ payeeId, pattern }: PayeeRuleOffer, name: string): NewCategorizationRule {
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

const PayeeRuleOffersContext = createContext<((offers: PayeeRuleOffer[]) => void) | null>(null);

/** Opens the review of rule offers; null outside the provider. */
export function useOpenPayeeRuleOffers() {
  return useContext(PayeeRuleOffersContext);
}

/**
 * Holds the review of rule offers, so it outlives what opened it: the
 * suggestions it follows are gone once they are accepted.
 */
export function PayeeRuleOffersProvider({ children }: { children: ReactNode }) {
  const [offers, setOffers] = useState<PayeeRuleOffer[] | null>(null);
  return (
    <PayeeRuleOffersContext.Provider value={setOffers}>
      {children}
      {offers && <PayeeRuleOffersDialog offers={offers} onClose={() => setOffers(null)} />}
    </PayeeRuleOffersContext.Provider>
  );
}

/**
 * One row per offer: the rule and what it would match. A row starts ticked
 * only when none of its matches shows another payee. Nothing is created
 * before the user confirms.
 */
export function PayeeRuleOffersDialog({
  offers,
  onClose,
}: {
  offers: PayeeRuleOffer[];
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const payees = usePayeeIndex();
  const rows = offers.map((offer) => {
    const payee = payees?.get(offer.payeeId);
    return { offer, payee, rule: offeredRule(offer, payee?.name ?? offer.pattern) };
  });
  const previews = useQueries({
    queries: rows.map(({ rule }) => ({
      queryKey: [QueryKeys.SPENDING_RULES, "preview", JSON.stringify(rule)],
      queryFn: () => previewCategorizationRule(rule),
    })),
  });
  // Only what the user ticked or unticked; the rest follows its preview.
  const [choices, setChoices] = useState(() => new Map<string, boolean>());
  const ticked = (index: number) =>
    choices.get(rows[index].offer.payeeId) ?? previews[index].data?.otherPayeeCount === 0;
  const chosen = rows.filter((_, index) => ticked(index));

  const create = useMutation({
    mutationFn: async () => {
      for (const { rule } of chosen) await createCategorizationRule(rule);
    },
    onSuccess: () => {
      toast.success(t("spending:payeeRuleOffers.created", { count: chosen.length }));
      onClose();
    },
    onError: () => toast.error(t("common:notifications.failed_to_create_rule")),
    // Also after a failure: the rules created before it stay.
    onSettled: () => queryClient.invalidateQueries({ queryKey: [QueryKeys.SPENDING_RULES] }),
  });

  return (
    <Dialog open onOpenChange={(open) => !open && !create.isPending && onClose()}>
      <DialogContent className="flex max-h-[90dvh] flex-col sm:max-w-xl">
        <DialogHeader className="shrink-0">
          <DialogTitle>{t("spending:payeeRuleOffers.title")}</DialogTitle>
          <DialogDescription>{t("spending:payeeRuleOffers.description")}</DialogDescription>
        </DialogHeader>
        <ul className="divide-border min-h-0 flex-1 divide-y overflow-y-auto rounded-lg border">
          {rows.map(({ offer, payee, rule }, index) => {
            const preview = previews[index].data;
            const included = ticked(index);
            return (
              <li key={offer.payeeId} className="flex items-start gap-3 px-4 py-2.5">
                <SelectionCheckbox
                  className="mt-1.5"
                  checked={included}
                  onCheckedChange={(on) =>
                    setChoices((current) => new Map(current).set(offer.payeeId, on))
                  }
                  aria-label={t("spending:payeeRuleOffers.include", { name: rule.name })}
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
                      {t("spending:payeeRuleOffers.rule", { pattern: offer.pattern })}
                    </p>
                    <p className="text-muted-foreground text-xs">
                      {!preview
                        ? "…"
                        : preview.matchCount > 0
                          ? t("spending:rules.previewMatches", { count: preview.matchCount })
                          : t("spending:rules.previewNoMatches")}
                    </p>
                    {preview && preview.otherPayeeCount > 0 && (
                      <p className="text-warning flex items-start gap-1 text-xs">
                        <Icons.AlertTriangle
                          className="mt-0.5 size-3 shrink-0"
                          aria-hidden="true"
                        />
                        {t("spending:rules.previewOtherPayee", {
                          count: preview.otherPayeeCount,
                        })}
                      </p>
                    )}
                  </div>
                </div>
              </li>
            );
          })}
        </ul>
        <DialogFooter className="shrink-0">
          <Button variant="outline" disabled={create.isPending} onClick={onClose}>
            {t("common:cancel")}
          </Button>
          <Button
            disabled={create.isPending || chosen.length === 0}
            onClick={() => create.mutate()}
          >
            {t("spending:payeeRuleOffers.create", { count: chosen.length })}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
