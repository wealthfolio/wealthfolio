import { useCallback, useEffect, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import type { TFunction } from "i18next";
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
  PrivacyAmount,
  useDateFormatting,
} from "@wealthfolio/ui";

import { useTaxonomy } from "@/hooks/use-taxonomies";
import { activityTexts } from "@/lib/activity-utils";
import { getCategoryLabel } from "@/lib/taxonomy-labels";

import { assignUncategorized, searchCashActivities } from "../adapters/cash-activities";
import { listSimilarActivities, setUnresolvedPayees } from "../adapters/payees";
import { getRuleOffer, rerunCategorizationRules } from "../adapters/rules";
import { useCategorizationRuleMutations } from "../hooks/use-categorization-rules";
import { useCreatePayee } from "../hooks/use-payees";
import { useRuleFormOptions } from "../hooks/use-rule-form-options";
import { invalidateSpendingCaches } from "../lib/invalidation";
import { OFFER_TOAST_CLASS } from "../lib/toast";
import type { CashActivity } from "../types/cash-activity";
import type { PayeeSummary } from "../types/payee";
import type { CategorizationRule, RuleOffer } from "../types/rule";
import { RuleEditModal } from "./rule-edit-modal";
import { ruleFromForm, type RuleFormCategoryOption } from "./rule-form";

/** The most transactions one offer covers, which is what one write takes. */
const MAX_OFFERED = 1_000;
const OFFER_DURATION = 12_000;
const CATEGORY_OFFER = "category-follow-up";
const PAYEE_OFFER = "payee-follow-up";

interface CategoryChoice {
  taxonomyId: string;
  categoryId: string;
}

/** The change offered for other transactions: a category, or else the payee. */
interface Offer {
  payee: PayeeSummary;
  category?: CategoryChoice;
  activities: CashActivity[];
}

/** A rule to review: the merchant's own one changed, or a new one. */
interface RuleReview {
  /** Without one, a new rule matches the offer's text. */
  payee?: PayeeSummary;
  category: CategoryChoice;
  offer: RuleOffer;
}

/**
 * What can follow a change made by hand to one transaction: the same change
 * on others like it, or a rule. Each is only offered, in a message, and is
 * reviewed before it is saved.
 */
export function useTransactionFollowUps() {
  const { t } = useTranslation();
  const [offer, setOffer] = useState<Offer>();
  const [rule, setRule] = useState<RuleReview>();
  const { categoryOptions } = useRuleFormOptions();

  // The messages act on this screen, so they go with it.
  useEffect(
    () => () => {
      toast.dismiss(CATEGORY_OFFER);
      toast.dismiss(PAYEE_OFFER);
    },
    [],
  );

  /** After a category was chosen for a transaction. */
  const offerCategory = useCallback(
    async (activityId: string, category: CategoryChoice) => {
      // A new offer replaces the last one in place. Dismissing it first would
      // remove the new one too when it comes within two frames: sonner applies
      // a dismissal by its ID two frames late.
      try {
        const activity = await getActivity(activityId);
        const payee = activity?.payee ?? undefined;
        const [ruleOffer, others] = await Promise.all([
          getRuleOffer(activityId),
          payee
            ? searchCashActivities({
                payeeIds: [payee.id],
                status: "uncategorized",
                limit: MAX_OFFERED,
              })
            : undefined,
        ]);
        // A payee can be on both spending and income, which have their own
        // categories.
        const activities = (others?.items ?? []).filter(
          (other) =>
            other.id !== activityId &&
            other.cashFlowBucket === activity?.cashFlowBucket &&
            other.splits.length === 0,
        );
        const applyToOthers = payee !== undefined &&
          activities.length > 0 && {
            label: t("spending:followUp.applyToOthers", { count: activities.length }),
            onClick: () => setOffer({ payee, category, activities }),
          };
        const reviewRule = ruleOffer && {
          label: t(ruleActionKey(ruleOffer)),
          onClick: () => setRule({ payee, category, offer: ruleOffer }),
        };
        if (!reviewRule && !applyToOthers) {
          toast.dismiss(CATEGORY_OFFER);
          return;
        }
        toast(
          (ruleOffer && ruleMessage(t, ruleOffer, category, categoryOptions)) ??
            t("spending:followUp.category", { name: payee?.name ?? ruleOffer?.text?.name }),
          {
            id: CATEGORY_OFFER,
            duration: OFFER_DURATION,
            className: OFFER_TOAST_CLASS,
            action: reviewRule || applyToOthers || undefined,
            cancel: reviewRule ? applyToOthers : false,
          },
        );
      } catch {
        // The change itself was saved; there is just nothing to offer.
        toast.dismiss(CATEGORY_OFFER);
      }
    },
    [t, categoryOptions],
  );

  /** After a payee was chosen for a transaction. */
  const offerPayee = useCallback(
    async (activityId: string) => {
      // As for the category: replaced in place, dismissed only for nothing.
      try {
        const [activity, activities] = await Promise.all([
          getActivity(activityId),
          listSimilarActivities(activityId),
        ]);
        const payee = activity?.payee;
        if (!payee || activities.length === 0) {
          toast.dismiss(PAYEE_OFFER);
          return;
        }
        toast(t("spending:followUp.payee", { count: activities.length }), {
          id: PAYEE_OFFER,
          duration: OFFER_DURATION,
          className: OFFER_TOAST_CLASS,
          action: {
            label: t("spending:followUp.review"),
            onClick: () => setOffer({ payee, activities }),
          },
        });
      } catch {
        // As above.
        toast.dismiss(PAYEE_OFFER);
      }
    },
    [t],
  );

  const dialogs = (
    <>
      {offer && <ApplyDialog {...offer} onClose={() => setOffer(undefined)} />}
      {rule && <RuleReviewDialog {...rule} onClose={() => setRule(undefined)} />}
    </>
  );
  return { offerCategory, offerPayee, dialogs };
}

function ruleActionKey({ winningRule, ownRule }: RuleOffer) {
  if (ownRule) return "spending:followUp.updateRule";
  return winningRule ? "spending:followUp.makeException" : "spending:followUp.createRule";
}

/**
 * Which rule stands in the way of the chosen category, or else the text a new
 * one is for.
 */
function ruleMessage(
  t: TFunction,
  { winningRule, ownRule, text }: RuleOffer,
  chosen: CategoryChoice,
  categoryOptions: RuleFormCategoryOption[],
): string | undefined {
  const labelOf = (of: Pick<CategorizationRule, "taxonomyId" | "categoryId">) =>
    categoryOptions.find(
      ({ taxonomyId, categoryId }) => taxonomyId === of.taxonomyId && categoryId === of.categoryId,
    )?.label;
  if (!winningRule) {
    const category = labelOf(chosen);
    return text && category
      ? t("spending:followUp.textRule", { text: text.pattern, category })
      : undefined;
  }
  if (ownRule && ownRule.id !== winningRule.id) {
    return t("spending:followUp.ruleUsedBefore", { winner: winningRule.name, rule: ownRule.name });
  }
  const category = labelOf(winningRule);
  return category && t("spending:followUp.ruleSets", { rule: winningRule.name, category });
}

/** The transaction as it is now, as its payee may have just changed. */
async function getActivity(id: string): Promise<CashActivity | undefined> {
  const { items } = await searchCashActivities({ activityIds: [id], limit: 1 });
  return items[0];
}

function ApplyDialog({ payee, category, activities, onClose }: Offer & { onClose: () => void }) {
  const { t } = useTranslation();
  const { formatDate } = useDateFormatting();
  const queryClient = useQueryClient();
  const { data: taxonomy } = useTaxonomy(category?.taxonomyId ?? null);
  const name = category && taxonomy?.categories.find((c) => c.id === category.categoryId)?.name;
  const categoryName =
    category && name
      ? getCategoryLabel(t, category.taxonomyId, category.categoryId, name)
      : undefined;

  const apply = useMutation({
    mutationFn: () =>
      category
        ? assignUncategorized(activities.map(({ id }) => ({ activityId: id, ...category })))
        : setUnresolvedPayees(
            activities.map(({ id }) => id),
            payee.id,
          ),
    onSuccess: (count) => {
      const skipped = activities.length - count;
      toast.success(
        t(category ? "spending:txTab.categorizedCount" : "spending:payees.setCount", { count }),
        {
          description: skipped > 0 ? t("spending:followUp.skipped", { count: skipped }) : undefined,
        },
      );
      onClose();
    },
    onError: () =>
      toast.error(
        t(category ? "common:notifications.failed_to_set_category" : "spending:payees.setFailed"),
      ),
    onSettled: () => invalidateSpendingCaches(queryClient),
  });

  return (
    <Dialog open onOpenChange={(open) => !open && !apply.isPending && onClose()}>
      <DialogContent className="flex max-h-[90dvh] flex-col">
        <DialogHeader>
          <DialogTitle>
            {category
              ? t("spending:followUp.categoryTitle", { name: categoryName })
              : t("spending:followUp.payeeTitle", { name: payee.name })}
          </DialogTitle>
          <DialogDescription>
            {category
              ? t("spending:followUp.categoryDescription", { name: payee.name })
              : t("spending:followUp.payeeDescription")}
          </DialogDescription>
        </DialogHeader>
        <ul className="divide-border min-h-0 flex-1 divide-y overflow-y-auto rounded-md border">
          {activities.map((activity) => {
            const { description, note } = activityTexts(activity.description, activity.notes);
            return (
              <li key={activity.id} className="flex items-center gap-3 px-3 py-2 text-sm">
                <span className="text-muted-foreground shrink-0 text-xs tabular-nums">
                  {formatDate(activity.activityDate)}
                </span>
                <span dir="auto" className="min-w-0 flex-1 truncate rtl:text-right">
                  {description ?? note ?? "—"}
                </span>
                <PrivacyAmount
                  value={activity.netAmount}
                  currency={activity.currency}
                  className="shrink-0 tabular-nums"
                />
              </li>
            );
          })}
        </ul>
        <DialogFooter>
          <Button variant="outline" disabled={apply.isPending} onClick={onClose}>
            {t("common:cancel")}
          </Button>
          <Button disabled={apply.isPending} onClick={() => apply.mutate()}>
            {t("spending:followUp.apply", { count: activities.length })}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function RuleReviewDialog({
  payee,
  category,
  offer: { winningRule, ownRule, priority, text },
  onClose,
}: RuleReview & { onClose: () => void }) {
  const { categoryOptions, accountOptions } = useRuleFormOptions();
  const queryClient = useQueryClient();
  const { create, update } = useCategorizationRuleMutations();
  const createPayee = useCreatePayee();
  return (
    <RuleEditModal
      open
      onClose={onClose}
      rule={ownRule ?? undefined}
      initialValues={{
        ...(!ownRule && {
          ...(payee
            ? { name: payee.name, matchType: "payee", matchPayee: { id: payee.id } }
            : text && { ...text, matchType: "contains" }),
          // An exception holds where the rule it is made to does.
          accountId: winningRule && !winningRule.isGlobal ? winningRule.accountId : null,
        }),
        ...category,
        priority,
      }}
      usedBefore={winningRule && winningRule.id !== ownRule?.id ? winningRule.name : undefined}
      categoryOptions={categoryOptions}
      accountOptions={accountOptions}
      onSave={async (values) => {
        try {
          const saved = await ruleFromForm(values, createPayee.mutateAsync);
          if (ownRule) await update.mutateAsync({ id: ownRule.id, patch: saved });
          else await create.mutateAsync(saved);
        } catch {
          // The mutation reports the error; the rule stays open to try again.
          return;
        }
        onClose();
        // Saving runs the rules in the background, without saying when it is
        // done. Runs wait for each other, so after this one the list is right.
        await rerunCategorizationRules(true).catch(() => undefined);
        invalidateSpendingCaches(queryClient);
      }}
      isLoading={create.isPending || update.isPending || createPayee.isPending}
    />
  );
}
