import { isValuationComplete } from "@/lib/valuation";
import { useIsMobileViewport } from "@/hooks/use-platform";
import { cn } from "@/lib/utils";
import type { NumberFormatting } from "@wealthfolio/ui";
import { getGoalFunding } from "@/adapters";
import { useAccounts } from "@/hooks/use-accounts";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { useCurrentValuation } from "@/hooks/use-current-account-valuations";
import { AccountPurpose } from "@/lib/constants";
import { QueryKeys } from "@/lib/query-keys";
import type { Account, GoalFundingRule, GoalFundingRuleInput } from "@/lib/types";
import { Button, useNumericDraft, useAmountFormatting, useNumberFormatting } from "@wealthfolio/ui";
import { Card, CardContent, CardHeader, CardTitle } from "@wealthfolio/ui/components/ui/card";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@wealthfolio/ui/components/ui/sheet";
import { Tooltip, TooltipContent, TooltipTrigger } from "@wealthfolio/ui/components/ui/tooltip";
import { useQueries } from "@tanstack/react-query";
import { useGoalPlanMutations } from "../hooks/use-goal-detail";
import { useGoalDetail } from "../hooks/use-goal-detail";
import { useGoals } from "../hooks/use-goals";
import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { Alert, AlertDescription } from "@wealthfolio/ui/components/ui/alert";
import {
  countedRetirementShare,
  computeAccountShares,
  SHARE_EPSILON,
  type AccountShares,
} from "./goal-funding-shares";

const TAX_BUCKET_COLORS: Record<string, string> = {
  taxable: "bg-amber-100 text-amber-800 dark:bg-amber-900/30 dark:text-amber-300",
  tax_deferred: "bg-blue-100 text-blue-800 dark:bg-blue-900/30 dark:text-blue-300",
  tax_free: "bg-green-100 text-green-800 dark:bg-green-900/30 dark:text-green-300",
};

// The theme's series colours, distinct and readable on the card; a long list
// of accounts reuses them in order.
const INDICATOR_COLORS = [
  "var(--series-1)",
  "var(--series-2)",
  "var(--series-3)",
  "var(--series-4)",
  "var(--series-5)",
  "var(--series-6)",
  "var(--series-7)",
  "var(--series-8)",
];

interface OtherGoalFundingRule extends GoalFundingRule {
  goalTitle: string;
}

interface AccountAllocationRow extends AccountShares {
  account: Account;
  thisShare: number;
  otherAllocations: OtherGoalFundingRule[];
}

interface Props {
  goalId: string;
  goalType: string;
  dcLinkedAccountIds?: string[];
  fundingReviewOpen?: boolean;
  onCloseFundingReview?: () => void;
  editing?: boolean;
  onEditingChange?: (editing: boolean) => void;
}

function SharePercentInput({
  label,
  value,
  onChange,
  onDraftChange,
}: {
  label: string;
  value: number;
  onChange: (value: number) => void;
  /** The valid value being typed, or undefined when there is none to preview. */
  onDraftChange: (value: number | undefined) => void;
}) {
  const draft = useNumericDraft(value, { acceptPercent: true, maximumFractionDigits: 1 });
  const commitDraftValue = () => {
    const result = draft.commit();
    onDraftChange(undefined);
    if (result.status === "valid") onChange(result.value);
  };

  return (
    <div className="bg-muted/70 flex h-8 w-20 shrink-0 items-center gap-1 rounded-md border px-2">
      <input
        type="text"
        inputMode="decimal"
        aria-label={label}
        {...draft.inputProps}
        onChange={(event) => {
          const result = draft.setText(event.currentTarget.value);
          onDraftChange(result.status === "valid" ? result.value : undefined);
        }}
        onBlur={commitDraftValue}
        className="text-foreground min-w-0 flex-1 bg-transparent text-end text-sm tabular-nums outline-none"
      />
      <span className="text-muted-foreground text-xs tabular-nums">%</span>
    </div>
  );
}

function formatShare(value: number, numbers: NumberFormatting): string {
  if (!Number.isFinite(value)) return numbers.formatPercent(0, { digits: 0 });
  const rounded = Math.abs(value) < SHARE_EPSILON ? 0 : value;
  return numbers.formatDecimal(rounded / 100, { style: "percent", maximumFractionDigits: 1 });
}

function clampShare(value: number): number {
  return Math.max(0, Math.min(100, value));
}

function allocationLabel(
  row: AccountAllocationRow,
  t: TFunction,
  numbers: NumberFormatting,
): string {
  if (row.overBy > SHARE_EPSILON)
    return t("goals:funding.over", { percent: formatShare(row.overBy, numbers) });
  return t("goals:funding.left", { percent: formatShare(row.left, numbers) });
}

function allocationLabelClass(row: AccountAllocationRow): string {
  if (row.overBy > SHARE_EPSILON) return "text-destructive";
  if (row.left <= SHARE_EPSILON) return "text-muted-foreground";
  return "text-muted-foreground";
}

export function GoalFundingEditor({
  goalId,
  goalType,
  dcLinkedAccountIds = [],
  fundingReviewOpen = false,
  onCloseFundingReview,
  editing,
  onEditingChange,
}: Props) {
  const { t } = useTranslation();
  const numbers = useNumberFormatting();
  const {
    accounts,
    isLoading: accountsLoading,
    error: accountsError,
  } = useAccounts({ accountPurpose: AccountPurpose.GOAL_FUNDING });
  const { goals, isLoading: goalsLoading, error: goalsError } = useGoals();
  const { fundingRules, isLoading: fundingLoading, error: fundingError } = useGoalDetail(goalId);
  const { saveFundingMutation } = useGoalPlanMutations(goalId);
  const isRetirement = goalType === "retirement";

  const activeAccounts = useMemo(() => accounts ?? [], [accounts]);
  const amountFormatting = useAmountFormatting();
  const { isBalanceHidden } = useBalancePrivacy();
  const accountIds = useMemo(() => activeAccounts.map((account) => account.id), [activeAccounts]);
  // The same current values core computes goal values from, in base currency.
  const {
    currentValuation,
    isLoading: valuationLoading,
    error: valuationError,
  } = useCurrentValuation({ type: "accounts", accountIds }, { includeAccounts: true });
  const amountForShare = useCallback(
    (accountId: string, percent: number): string | null => {
      if (isBalanceHidden || valuationError) return null;
      const valuation = currentValuation?.accounts.find((v) => v.accountId === accountId);
      if (
        !valuation ||
        !isValuationComplete(valuation.valueStatus) ||
        !Number.isFinite(valuation.totalValueBase)
      )
        return null;
      return amountFormatting.formatCompactAmount(
        (valuation.totalValueBase * percent) / 100,
        valuation.baseCurrency,
      );
    },
    [amountFormatting, currentValuation, isBalanceHidden, valuationError],
  );

  const [sharePercents, setSharePercents] = useState<Map<string, number>>(new Map());
  // Shares still being typed. Save and the overage check use them so the click
  // that blurs a share input is not dropped on a still-disabled Save button.
  const [typedShares, setTypedShares] = useState<Map<string, number>>(new Map());
  const [taxBuckets, setTaxBuckets] = useState<Map<string, string>>(new Map());
  const [dirty, setDirty] = useState(false);
  const [internalEditing, setInternalEditing] = useState(false);
  const [detailsOpen, setDetailsOpen] = useState(false);
  const isEditing = editing ?? internalEditing;
  const setEditing = useCallback(
    (next: boolean) => {
      if (onEditingChange) {
        onEditingChange(next);
      } else {
        setInternalEditing(next);
      }
    },
    [onEditingChange],
  );

  const resetDraft = useCallback(() => {
    const spMap = new Map<string, number>();
    const tbMap = new Map<string, string>();
    for (const rule of fundingRules) {
      spMap.set(rule.accountId, rule.sharePercent);
      if (rule.taxBucket) tbMap.set(rule.accountId, rule.taxBucket);
    }
    setSharePercents(spMap);
    setTypedShares(new Map());
    setTaxBuckets(tbMap);
    setDirty(false);
  }, [fundingRules]);

  useEffect(() => {
    if (!isEditing) resetDraft();
  }, [isEditing, resetDraft]);

  const participatingGoals = useMemo(
    () => goals.filter((goal) => goal.statusLifecycle === "active"),
    [goals],
  );
  const currentGoal = useMemo(() => goals.find((goal) => goal.id === goalId), [goalId, goals]);
  const retirementGoalIds = useMemo(
    () => new Set(goals.filter((goal) => goal.goalType === "retirement").map((goal) => goal.id)),
    [goals],
  );
  const otherGoals = useMemo(
    () => participatingGoals.filter((goal) => goal.id !== goalId),
    [goalId, participatingGoals],
  );

  const otherFundingQueries = useQueries({
    queries: otherGoals.map((goal) => ({
      queryKey: QueryKeys.goalFunding(goal.id),
      queryFn: () => getGoalFunding(goal.id),
      staleTime: 30_000,
    })),
  });

  const otherFundingRules: OtherGoalFundingRule[] = otherFundingQueries.flatMap((query, index) => {
    const goal = otherGoals[index];
    return (query.data ?? []).map((rule) => ({
      ...rule,
      goalTitle: goal?.title ?? t("goals:detail.goal_fallback"),
    }));
  });

  // Only savings goals set shares aside; the retirement plan's shares never block them.
  const otherReservedByAccount = new Map<string, number>();
  for (const rule of otherFundingRules) {
    if (retirementGoalIds.has(rule.goalId)) continue;
    otherReservedByAccount.set(
      rule.accountId,
      (otherReservedByAccount.get(rule.accountId) ?? 0) + rule.sharePercent,
    );
  }

  const allocationRows = useMemo<AccountAllocationRow[]>(() => {
    return activeAccounts
      .map((account) => {
        const otherAllocations = otherFundingRules.filter((rule) => rule.accountId === account.id);
        const thisShare = typedShares.get(account.id) ?? sharePercents.get(account.id) ?? 0;
        return {
          account,
          thisShare,
          otherAllocations,
          ...computeAccountShares({
            thisShare,
            isRetirement,
            otherRules: otherAllocations,
            retirementGoalIds,
          }),
        };
      })
      .filter((row) => sharePercents.has(row.account.id) || row.total > SHARE_EPSILON);
  }, [
    activeAccounts,
    isRetirement,
    otherFundingRules,
    retirementGoalIds,
    sharePercents,
    typedShares,
  ]);

  const allocationByAccountId = useMemo(
    () => new Map(allocationRows.map((row) => [row.account.id, row])),
    [allocationRows],
  );

  const invalidAllocationRows = useMemo(
    () =>
      allocationRows.filter(
        (row) => sharePercents.has(row.account.id) && row.overBy > SHARE_EPSILON,
      ),
    [allocationRows, sharePercents],
  );
  const hasInvalidAllocations = invalidAllocationRows.length > 0;
  const hasTypedChanges = Array.from(typedShares).some(
    ([accountId, percent]) => percent !== sharePercents.get(accountId),
  );

  const addAccount = (accountId: string) => {
    const maxForThisGoal = isRetirement
      ? 100
      : Math.max(0, 100 - (otherReservedByAccount.get(accountId) ?? 0));
    setSharePercents((prev) => new Map(prev).set(accountId, Math.min(100, maxForThisGoal)));
    setDirty(true);
  };

  const removeAccount = useCallback((accountId: string) => {
    setSharePercents((prev) => {
      const next = new Map(prev);
      next.delete(accountId);
      return next;
    });
    setTaxBuckets((prev) => {
      const next = new Map(prev);
      next.delete(accountId);
      return next;
    });
    setDirty(true);
  }, []);

  const updateSharePercent = useCallback((accountId: string, value: number) => {
    setSharePercents((prev) => new Map(prev).set(accountId, clampShare(value)));
    setDirty(true);
  }, []);

  const updateTypedShare = useCallback((accountId: string, value: number | undefined) => {
    setTypedShares((prev) => {
      const next = new Map(prev);
      if (value === undefined) next.delete(accountId);
      else next.set(accountId, clampShare(value));
      return next;
    });
  }, []);

  const cycleTaxBucket = useCallback((accountId: string) => {
    const order = ["taxable", "tax_deferred", "tax_free"];
    setTaxBuckets((prev) => {
      const next = new Map(prev);
      const current = prev.get(accountId);
      const idx = current ? order.indexOf(current) : -1;
      next.set(accountId, order[(idx + 1) % order.length]);
      return next;
    });
    setDirty(true);
  }, []);

  const handleSave = useCallback(() => {
    if (hasInvalidAllocations) return;
    const rules: GoalFundingRuleInput[] = [];
    for (const [accountId, percent] of sharePercents) {
      rules.push({
        accountId,
        // A WebView may deliver the click before the share input's blur commits.
        sharePercent: typedShares.get(accountId) ?? percent,
        taxBucket: isRetirement ? taxBuckets.get(accountId) : undefined,
      });
    }
    saveFundingMutation.mutate(rules);
    setDirty(false);
    setEditing(false);
  }, [
    hasInvalidAllocations,
    sharePercents,
    typedShares,
    taxBuckets,
    isRetirement,
    saveFundingMutation,
    setEditing,
  ]);

  const handleCancel = useCallback(() => {
    resetDraft();
    setEditing(false);
  }, [resetDraft, setEditing]);

  const dcLinkedSet = useMemo(() => new Set(dcLinkedAccountIds), [dcLinkedAccountIds]);

  const includedAccounts = useMemo(
    () => activeAccounts.filter((a) => sharePercents.has(a.id)),
    [activeAccounts, sharePercents],
  );

  const availableAccounts = activeAccounts.filter(
    (a) =>
      !sharePercents.has(a.id) &&
      !dcLinkedSet.has(a.id) &&
      (isRetirement || (otherReservedByAccount.get(a.id) ?? 0) < 100 - SHARE_EPSILON),
  );

  const allocationGoalColumns = useMemo(() => {
    const idsWithAllocation = new Set<string>();
    if (sharePercents.size > 0) idsWithAllocation.add(goalId);
    for (const rule of otherFundingRules) idsWithAllocation.add(rule.goalId);

    const columns = participatingGoals
      .filter((goal) => idsWithAllocation.has(goal.id))
      .map((goal) => ({ id: goal.id, title: goal.title }));

    if (sharePercents.size > 0 && !columns.some((goal) => goal.id === goalId)) {
      columns.unshift({ id: goalId, title: currentGoal?.title ?? t("goals:funding.this_goal") });
    }

    return columns;
  }, [currentGoal?.title, goalId, otherFundingRules, participatingGoals, sharePercents.size, t]);

  // The dashboard describes saved shares, even if an independent edit is in progress.
  const renderFundingReview = () => {
    if (accountsError || goalsError || fundingError || otherFundingQueries.some((q) => q.isError)) {
      return <p role="alert">{t("goals:funding.review_error")}</p>;
    }
    if (
      accountsLoading ||
      goalsLoading ||
      fundingLoading ||
      valuationLoading ||
      otherFundingQueries.some((q) => q.isPending)
    ) {
      return <p role="status">{t("common:loading")}</p>;
    }
    if (activeAccounts.length === 0) return <p>{t("goals:funding.no_active_accounts")}</p>;

    const savedShares = new Map(fundingRules.map((rule) => [rule.accountId, rule.sharePercent]));
    return (
      <ul className="divide-border divide-y">
        {activeAccounts.map(({ id, name }) => {
          const requested = savedShares.get(id) ?? 0;
          const reserved = otherReservedByAccount.get(id) ?? 0;
          const counted = countedRetirementShare(requested, reserved);
          const pension = dcLinkedSet.has(id);
          return (
            <li key={id} className="space-y-1 py-3 text-sm">
              <div className="flex flex-wrap items-baseline justify-between gap-2 font-medium">
                <span className="min-w-0 wrap-anywhere">{name}</span>
                {!pension && counted > 0 && !isBalanceHidden && (
                  <span className="tabular-nums">
                    {amountForShare(id, counted) ?? t("goals:dashboard.progress.not_available")}
                  </span>
                )}
              </div>
              <div className="text-muted-foreground flex flex-wrap gap-x-3 gap-y-1 text-xs tabular-nums">
                {pension ? (
                  t("goals:funding.pension_tooltip")
                ) : (
                  <>
                    <span>
                      {t("goals:funding.requested", { percent: formatShare(requested, numbers) })}
                    </span>
                    <span>
                      {t("goals:funding.used_by_other_goals", {
                        percent: formatShare(reserved, numbers),
                      })}
                    </span>
                    <span className="text-foreground font-medium">
                      {t("goals:funding.counting", { percent: formatShare(counted, numbers) })}
                    </span>
                  </>
                )}
              </div>
            </li>
          );
        })}
      </ul>
    );
  };

  return (
    <>
      <Card>
        <CardHeader className="flex-row items-start justify-between pb-4">
          <CardTitle className="text-md leading-none tracking-tight">
            {t("goals:funding.account_shares")}
          </CardTitle>
          {isEditing ? (
            <div className="flex gap-1.5">
              <Button
                variant="ghost"
                size="sm"
                className="h-7 text-xs"
                onClick={() => setDetailsOpen(true)}
              >
                {t("common:details")}
              </Button>
              <Button variant="ghost" size="sm" className="h-7 text-xs" onClick={handleCancel}>
                {t("common:cancel")}
              </Button>
              <Button
                size="sm"
                className="h-7 text-xs"
                onClick={handleSave}
                disabled={
                  saveFundingMutation.isPending ||
                  !(dirty || hasTypedChanges) ||
                  hasInvalidAllocations
                }
              >
                {saveFundingMutation.isPending ? t("goals:funding.saving") : t("common:save")}
              </Button>
            </div>
          ) : (
            <div className="flex items-center gap-3">
              <button
                type="button"
                onClick={() => setDetailsOpen(true)}
                className="text-muted-foreground hover:text-foreground text-xs underline underline-offset-4 transition-colors"
              >
                {t("common:details")}
              </button>
              <button
                type="button"
                onClick={() => setEditing(true)}
                aria-label={t("goals:funding.edit_account_shares")}
                className="text-muted-foreground hover:text-foreground inline-flex shrink-0 items-center gap-1.5 text-sm transition-colors"
              >
                <Icons.Pencil className="h-3.5 w-3.5" />
                {t("common:edit")}
              </button>
            </div>
          )}
        </CardHeader>
        <CardContent>
          {isEditing ? (
            /* ── Edit mode ── */
            <div className="space-y-3">
              <p className="text-muted-foreground text-2xs">
                {isRetirement
                  ? t("goals:funding.retirement_share_note")
                  : t("goals:funding.reserved_share_note")}
              </p>

              {includedAccounts.length > 0 && (
                <div className="space-y-1">
                  {includedAccounts.map((a) => {
                    const isDcLinked = dcLinkedSet.has(a.id);
                    const tb = taxBuckets.get(a.id);
                    const committedPercent = sharePercents.get(a.id) ?? 100;
                    const allocation = allocationByAccountId.get(a.id);
                    // Includes a share still being typed, like the allocation labels.
                    const percent = allocation?.thisShare ?? committedPercent;
                    const overBy = allocation?.overBy ?? 0;
                    const maxForThisGoal = allocation?.maxForThisGoal ?? 100;
                    const otherTotal = allocation?.otherReserved ?? 0;
                    const hasOverage = overBy > SHARE_EPSILON;
                    // The retirement plan counts less than its share when savings goals set
                    // part of the account aside, and nothing counts a share it leaves unused.
                    const counted = allocation?.retirementCounted ?? percent;
                    const countsLess = isRetirement && counted < percent - SHARE_EPSILON;
                    const unassigned = isRetirement
                      ? (allocation?.free ?? 0)
                      : (allocation?.left ?? 0);
                    const offerMax = isRetirement ? unassigned > SHARE_EPSILON : hasOverage;

                    return (
                      <div
                        key={a.id}
                        className={`rounded-lg px-3 py-2.5 ${
                          hasOverage ? "bg-destructive/5 ring-destructive/30 ring-1" : "bg-muted/30"
                        }`}
                      >
                        <div className="flex items-center gap-3">
                          <div className="min-w-0 flex-1">
                            <span className="block truncate text-sm font-semibold">{a.name}</span>
                            {!isDcLinked &&
                              amountForShare(a.id, isRetirement ? counted : percent) && (
                                <span className="text-muted-foreground text-2xs block tabular-nums">
                                  {amountForShare(a.id, isRetirement ? counted : percent)}
                                </span>
                              )}
                          </div>

                          {/* Tax bucket pill (retirement only) */}
                          {isRetirement && !isDcLinked && (
                            <button
                              onClick={() => cycleTaxBucket(a.id)}
                              className={`text-2xs shrink-0 rounded-full px-2 py-0.5 font-medium transition-colors ${
                                tb
                                  ? (TAX_BUCKET_COLORS[tb] ?? "")
                                  : "bg-muted text-muted-foreground"
                              }`}
                              title={t("goals:funding.change_tax_bucket")}
                            >
                              {tb
                                ? t(`goals:funding.tax_bucket.${tb}`)
                                : t("goals:funding.set_type")}
                            </button>
                          )}

                          {!isDcLinked && allocation && !isRetirement && (
                            <span
                              className={`text-2xs w-16 shrink-0 text-end font-medium tabular-nums ${allocationLabelClass(allocation)}`}
                            >
                              {allocationLabel(allocation, t, numbers)}
                            </span>
                          )}

                          {/* Share % input */}
                          {!isDcLinked && (
                            <SharePercentInput
                              label={a.name}
                              value={committedPercent}
                              onChange={(value) => updateSharePercent(a.id, value)}
                              onDraftChange={(value) => updateTypedShare(a.id, value)}
                            />
                          )}

                          {/* DC linked badge */}
                          {isDcLinked && (
                            <Tooltip>
                              <TooltipTrigger>
                                <span className="text-muted-foreground text-2xs flex items-center gap-0.5">
                                  <Icons.ShieldCheck className="h-3 w-3" />{" "}
                                  {t("goals:funding.pension")}
                                </span>
                              </TooltipTrigger>
                              <TooltipContent className="text-xs">
                                {t("goals:funding.pension_tooltip")}
                              </TooltipContent>
                            </Tooltip>
                          )}

                          {/* Remove button */}
                          {!isDcLinked && (
                            <button
                              onClick={() => removeAccount(a.id)}
                              className="text-muted-foreground hover:text-foreground shrink-0 rounded-md p-1 transition-colors"
                              aria-label={t("goals:funding.remove_account", { name: a.name })}
                            >
                              <Icons.X className="h-3.5 w-3.5" />
                            </button>
                          )}
                        </div>

                        {allocation && !isDcLinked && (
                          <div className="mt-2">
                            {(otherTotal > SHARE_EPSILON || hasOverage || offerMax) && (
                              <div className="text-muted-foreground text-2xs flex items-center justify-between gap-3">
                                <span className="truncate">
                                  {otherTotal > SHARE_EPSILON
                                    ? t("goals:funding.used_by_other_goals", {
                                        percent: formatShare(otherTotal, numbers),
                                      })
                                    : t("goals:funding.still_unassigned", {
                                        percent: formatShare(unassigned, numbers),
                                      })}
                                </span>
                                {countsLess && (
                                  <span className="text-foreground shrink-0 font-medium tabular-nums">
                                    {t("goals:funding.counting", {
                                      percent: formatShare(counted, numbers),
                                    })}
                                  </span>
                                )}
                                {offerMax && (
                                  <button
                                    type="button"
                                    className={`shrink-0 font-medium underline underline-offset-2 ${
                                      isRetirement ? "text-foreground" : "text-destructive"
                                    }`}
                                    onClick={() => updateSharePercent(a.id, maxForThisGoal)}
                                  >
                                    {t("goals:funding.use_max", {
                                      percent: formatShare(maxForThisGoal, numbers),
                                    })}
                                  </button>
                                )}
                              </div>
                            )}
                            {hasOverage && (
                              <p className="text-destructive text-2xs mt-1">
                                {t("goals:funding.overallocated", {
                                  percent: formatShare(overBy, numbers),
                                })}
                              </p>
                            )}
                          </div>
                        )}
                      </div>
                    );
                  })}
                </div>
              )}

              {/* Available accounts to add */}
              {availableAccounts.length > 0 && (
                <div className="space-y-1">
                  <p className="text-muted-foreground text-2xs px-1 tracking-wider uppercase">
                    {t("goals:funding.add_accounts")}
                  </p>
                  {availableAccounts.map((a) => (
                    <button
                      key={a.id}
                      onClick={() => addAccount(a.id)}
                      className="hover:bg-muted/50 flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-start transition-colors"
                    >
                      <Icons.Plus className="text-muted-foreground h-3 w-3 shrink-0" />
                      <span className="min-w-0 flex-1 truncate text-xs">{a.name}</span>
                      <span className="text-muted-foreground text-2xs">{a.accountType}</span>
                    </button>
                  ))}
                </div>
              )}

              {activeAccounts.length === 0 && (
                <p className="text-muted-foreground text-xs">
                  {t("goals:funding.no_active_accounts")}
                </p>
              )}

              {hasInvalidAllocations && (
                <Alert variant="destructive" className="text-2xs px-3 py-2">
                  <AlertDescription>
                    {t("goals:funding.accounts_exceed_share", {
                      count: invalidAllocationRows.length,
                    })}
                  </AlertDescription>
                </Alert>
              )}
            </div>
          ) : (
            /* ── Read mode ── */
            <div>
              {includedAccounts.length === 0 ? (
                <p className="text-muted-foreground py-2 text-xs">
                  {t("goals:funding.no_accounts_assigned")}{" "}
                  <button
                    className="text-foreground underline underline-offset-2"
                    onClick={() => setEditing(true)}
                  >
                    {t("goals:funding.add_accounts_action")}
                  </button>
                </p>
              ) : (
                <div className="divide-border divide-y">
                  {includedAccounts.map((a, i) => {
                    const percent = sharePercents.get(a.id) ?? 0;
                    const counted = allocationByAccountId.get(a.id)?.retirementCounted ?? percent;
                    const tb = taxBuckets.get(a.id);
                    const tbLabel = tb ? t(`goals:funding.tax_bucket.${tb}`) : null;
                    return (
                      <div
                        key={a.id}
                        className="flex items-center gap-3 py-2.5 first:pt-0 last:pb-0"
                      >
                        <span
                          className="h-3 w-3 shrink-0 rounded"
                          style={{ backgroundColor: INDICATOR_COLORS[i % INDICATOR_COLORS.length] }}
                        />
                        <span className="min-w-0 flex-1 truncate text-xs font-medium">
                          {a.name}
                        </span>
                        {isRetirement && tbLabel && (
                          <span
                            className={`text-2xs shrink-0 rounded-full px-1.5 py-0.5 font-medium ${tb ? (TAX_BUCKET_COLORS[tb] ?? "") : ""}`}
                          >
                            {tbLabel}
                          </span>
                        )}
                        {isRetirement && counted < percent - SHARE_EPSILON && (
                          <span className="text-muted-foreground text-2xs shrink-0 tabular-nums">
                            {t("goals:funding.counting", {
                              percent: formatShare(counted, numbers),
                            })}
                          </span>
                        )}
                        {amountForShare(a.id, isRetirement ? counted : percent) && (
                          <span className="text-muted-foreground shrink-0 text-xs tabular-nums">
                            {amountForShare(a.id, isRetirement ? counted : percent)}
                          </span>
                        )}
                        <span className="text-sm font-semibold tabular-nums">
                          {formatShare(percent, numbers)}
                        </span>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          )}
        </CardContent>
      </Card>
      <AllocationDetailsSheet
        open={detailsOpen || fundingReviewOpen}
        onOpenChange={(open) => {
          if (fundingReviewOpen && !open) onCloseFundingReview?.();
          else setDetailsOpen(open);
        }}
        fundingReview={fundingReviewOpen ? renderFundingReview() : null}
        rows={allocationRows}
        goalColumns={allocationGoalColumns}
        currentGoalId={goalId}
        retirementGoalIds={retirementGoalIds}
      />
    </>
  );
}

function AllocationDetailsSheet({
  open,
  onOpenChange,
  rows,
  fundingReview,
  goalColumns,
  currentGoalId,
  retirementGoalIds,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  rows: AccountAllocationRow[];
  fundingReview: React.ReactNode;
  goalColumns: { id: string; title: string }[];
  currentGoalId: string;
  retirementGoalIds: ReadonlySet<string>;
}) {
  const { t } = useTranslation();
  const isMobile = useIsMobileViewport();
  const numbers = useNumberFormatting();
  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent
        side={isMobile ? "bottom" : "inline-end"}
        className={cn(
          "flex h-full flex-col p-0",
          isMobile ? "mx-1 rounded-t-4xl [--overlay-max-height:90dvh]" : "w-full sm:max-w-3xl",
        )}
      >
        <SheetHeader className="border-border border-b px-6 py-5">
          <SheetTitle>{t("goals:funding.allocation_details")}</SheetTitle>
          <SheetDescription>
            {fundingReview
              ? t("goals:funding.retirement_share_note")
              : t("goals:funding.allocation_details_description")}
          </SheetDescription>
        </SheetHeader>

        <div className="min-h-0 flex-1 overflow-y-auto px-6 py-5">
          {fundingReview ? (
            fundingReview
          ) : rows.length === 0 ? (
            <p className="text-muted-foreground text-sm">{t("goals:funding.no_active_shares")}</p>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full min-w-160 border-separate border-spacing-0 text-sm">
                <thead>
                  <tr className="text-muted-foreground text-2xs text-start tracking-[0.18em] uppercase">
                    <th className="border-border border-b py-2 pe-4 font-medium">
                      {t("common:account")}
                    </th>
                    {goalColumns.map((goal) => (
                      <th
                        key={goal.id}
                        className="border-border border-b px-3 py-2 text-end font-medium"
                      >
                        {goal.id === currentGoalId ? t("goals:funding.this_goal") : goal.title}
                      </th>
                    ))}
                    <th className="border-border border-b px-3 py-2 text-end font-medium">
                      {t("goals:funding.free")}
                    </th>
                    <th className="border-border border-b py-2 ps-3 text-end font-medium">
                      {t("common:total")}
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {rows.map((row) => {
                    const isOver = row.overBy > SHARE_EPSILON;
                    return (
                      <tr key={row.account.id}>
                        <td className="border-border border-b py-3 pe-4">
                          <div className="font-medium">{row.account.name}</div>
                          <div className="text-muted-foreground text-xs">
                            {row.account.accountType}
                          </div>
                        </td>
                        {goalColumns.map((goal) => (
                          <td
                            key={goal.id}
                            className="border-border border-b px-3 py-3 text-end tabular-nums"
                          >
                            {formatShare(
                              shareForGoal(row, goal.id, currentGoalId, retirementGoalIds),
                              numbers,
                            )}
                          </td>
                        ))}
                        <td className="border-border border-b px-3 py-3 text-end tabular-nums">
                          {formatShare(row.free, numbers)}
                        </td>
                        <td
                          className={`border-border border-b py-3 ps-3 text-end font-semibold tabular-nums ${
                            isOver ? "text-destructive" : ""
                          }`}
                        >
                          {formatShare(row.total, numbers)}
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </div>
      </SheetContent>
    </Sheet>
  );
}

function shareForGoal(
  row: AccountAllocationRow,
  goalId: string,
  currentGoalId: string,
  retirementGoalIds: ReadonlySet<string>,
): number {
  // The retirement plan's column shows what it counts, so each row adds up to 100%.
  if (retirementGoalIds.has(goalId)) return row.retirementCounted;
  if (goalId === currentGoalId) return row.thisShare;
  return row.otherAllocations
    .filter((allocation) => allocation.goalId === goalId)
    .reduce((sum, allocation) => sum + allocation.sharePercent, 0);
}
