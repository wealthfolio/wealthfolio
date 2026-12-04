import { getCategoryLabel } from "@/lib/taxonomy-labels";
import { getBudgetGroupLabel } from "@/features/spending/lib/labels";
import { useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  Button,
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuGroup,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  Icons,
  isKeyboardEventComposing,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Sheet,
  SheetContent,
  SheetHeader,
  SheetTitle,
  SheetTrigger,
  Skeleton,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
  PrivacyAmount,
  useIsMobile,
  useNumericDraft,
  useNumberFormatting,
} from "@wealthfolio/ui";
import { Switch } from "@wealthfolio/ui/components/ui/switch";
import { cardSurfaceClassName } from "@wealthfolio/ui/components/ui/card";

import { cn } from "@/lib/utils";

import { useBudget, useBudgetMutations } from "../hooks/use-budget";
import { groupAllocation, totalAllocation } from "../lib/budget-allocation";
import { SPENDING_THEME, tint } from "../lib/theme";
import type {
  BudgetCategoryRow,
  BudgetGroup,
  BudgetGroupRow,
  BudgetPacing,
  BudgetRolloverSetting,
  BudgetSnapshot,
  BudgetTarget,
} from "../types/budget";

import { AmountInput } from "./amount-input";
import { BudgetPacingPopover } from "./budget-pacing-popover";
import { CategoryIcon } from "./category-chips";
import { EXTENDED_PALETTE } from "./color-picker";
import { IconPicker } from "./icon-picker";
import { badgeVariants } from "@wealthfolio/ui";

const SAVINGS_TAXONOMY = "savings_categories";

export type BudgetEditorMode = "setup" | "monthly";

/** `target` is the row stored for the period being edited, when there is one. */
type SaveCategoryPacing = (
  row: BudgetCategoryRow,
  target: BudgetTarget | undefined,
  pacing: BudgetPacing,
  dueDay: number | null,
) => void;

interface BudgetEditorProps {
  mode: BudgetEditorMode;
  periodKey: string;
}

function currentMonthKey() {
  const now = new Date();
  return `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}`;
}

export function BudgetEditor({ mode, periodKey }: BudgetEditorProps) {
  const { t } = useTranslation();
  const { data: budget, isLoading: budgetLoading, error, refetch } = useBudget(periodKey);
  const mutations = useBudgetMutations(periodKey);

  const periodForWrite = periodKey || "default";
  const monthMode = mode === "monthly";
  const currency = budget?.computed.currency ?? "USD";
  const targets = budget?.state.targets ?? [];
  const rolloverSettings = budget?.state.rolloverSettings ?? [];
  const groups = budget?.state.groups ?? [];

  const saveGroupBuffer = (row: BudgetGroupRow, amount: string) => {
    mutations.upsertTarget.mutate({
      periodKey: periodForWrite,
      targetType: "group_buffer",
      groupId: row.group.id,
      amount: amount || "0",
    });
  };

  const saveCategoryTarget = (row: BudgetCategoryRow, amount: string) => {
    mutations.upsertTarget.mutate({
      periodKey: periodForWrite,
      targetType: "category",
      taxonomyId: row.taxonomyId,
      categoryId: row.categoryId,
      amount: amount || "0",
    });
  };

  // Setup edits the default row; the monthly view writes an override for this
  // month, keeping the amount it shows.
  const saveCategoryPacing: SaveCategoryPacing = (row, target, pacing, dueDay) => {
    mutations.upsertTarget.mutate({
      periodKey: periodForWrite,
      targetType: "category",
      taxonomyId: row.taxonomyId,
      categoryId: row.categoryId,
      amount: target?.amount ?? String(row.target),
      pacing,
      dueDay,
    });
  };

  const deleteMonthOverride = (target: BudgetTarget | undefined) => {
    if (target) mutations.removeTarget.mutate(target.id);
  };

  if (budgetLoading) return <BudgetSkeleton />;
  if (error) return <BudgetErrorState error={error} onRetry={() => refetch()} />;
  if (!budget) return null;

  // Pool of categories the user can pull *into* a given group. Other groups'
  // top-level categories + any top-level ungrouped strays. Subcategories are
  // excluded because they inherit a group through their parent and aren't
  // valid direct targets for `budget_group_assignments`.
  const allCategoryPool: CategoryPoolEntry[] = [
    ...budget.computed.groupRows.flatMap((g) =>
      g.categories
        .filter((c) => !c.parentId)
        .map((c) => ({
          category: c,
          fromGroupId: g.group.id,
          fromGroupName: g.group.name,
        })),
    ),
    ...budget.computed.ungroupedRows
      .filter((c) => !c.parentId)
      .map((c) => ({
        category: c,
        fromGroupId: null,
        fromGroupName: null,
      })),
  ];

  const groupSection = (
    <div className="space-y-2">
      {budget.computed.groupRows.map((row) => (
        <GroupBudgetSection
          key={row.group.id}
          row={row}
          groups={groups}
          targets={targets}
          rolloverSettings={rolloverSettings}
          currency={currency}
          periodKey={periodForWrite}
          monthMode={monthMode}
          mode={mode}
          categoryPool={allCategoryPool}
          onSaveGroupBuffer={saveGroupBuffer}
          onSaveCategoryTarget={saveCategoryTarget}
          onSaveCategoryPacing={saveCategoryPacing}
          onDeleteOverride={deleteMonthOverride}
          onMoveCategory={(category, groupId) =>
            mutations.assignCategory.mutate({
              taxonomyId: category.taxonomyId,
              categoryId: category.categoryId,
              groupId,
            })
          }
          onUpdateGroup={(patch) => mutations.updateGroup.mutate({ id: row.group.id, patch })}
          onDeleteGroup={(reassignToGroupId) =>
            mutations.removeGroup.mutate({ id: row.group.id, reassignToGroupId })
          }
          canDelete={row.group.key !== "other" && groups.some((g) => g.id !== row.group.id)}
          deletePending={mutations.removeGroup.isPending}
          rolloverPending={mutations.removeRollover.isPending || mutations.upsertRollover.isPending}
          onRemoveGroupRollover={(id, onSuccess) =>
            mutations.removeRollover.mutate(id, { onSuccess })
          }
          onSaveGroupRollover={(enabled, startingBalance) =>
            mutations.upsertRollover.mutate({
              targetType: "group",
              groupId: row.group.id,
              enabled,
              startMonth: monthMode ? periodForWrite : currentMonthKey(),
              startingBalance:
                startingBalance ??
                findGroupRollover(rolloverSettings, row.group.id)?.startingBalance ??
                "0",
            })
          }
          onToggleCategoryRollover={(category, enabled) =>
            mutations.upsertRollover.mutate({
              targetType: "category",
              taxonomyId: category.taxonomyId,
              categoryId: category.categoryId,
              enabled,
              startMonth: monthMode ? periodForWrite : currentMonthKey(),
              startingBalance:
                findCategoryRollover(rolloverSettings, category)?.startingBalance ?? "0",
            })
          }
        />
      ))}

      {mode === "setup" && (
        <div className="flex items-center gap-2 pt-1">
          <Button
            size="sm"
            variant="ghost"
            onClick={() =>
              mutations.createGroup.mutate({
                name: t("spending:budgetEditor.newGroup"),
                // No colour: the group shows the theme's Spending colour until one is picked.
                icon: "Folder",
              })
            }
            className="text-muted-foreground hover:text-foreground h-8 gap-1.5 px-2 text-xs"
          >
            <Icons.Plus className="h-3.5 w-3.5" />
            {t("spending:budgetEditor.addGroup")}
          </Button>
          <Button
            size="sm"
            variant="ghost"
            onClick={() => mutations.resetGroups.mutate()}
            className="text-muted-foreground hover:text-foreground h-8 gap-1.5 px-2 text-xs"
          >
            <Icons.Refresh className="h-3.5 w-3.5" />
            {t("spending:budgetEditor.resetDefaults")}
          </Button>
        </div>
      )}
    </div>
  );

  const incomePanel = (
    <IncomeSourcesPanel
      rows={budget.computed.incomeRows}
      targets={targets}
      currency={currency}
      periodKey={periodForWrite}
      monthMode={monthMode}
      mode={mode}
      onSaveTarget={saveCategoryTarget}
      onDeleteOverride={deleteMonthOverride}
    />
  );

  if (mode === "monthly") {
    return (
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-[minmax(0,1fr)_20rem]">
        <div className="space-y-4">
          <BudgetSummary budget={budget} currency={currency} mode={mode} />
          <BudgetFxNote budget={budget} currency={currency} />
          {groupSection}
        </div>
        <div className="space-y-4">
          {incomePanel}
          <CopyFromMonthRow
            currentPeriodKey={periodForWrite}
            onCopy={(sourcePeriodKey, overwrite) =>
              mutations.copyFromMonth.mutate({ sourcePeriodKey, overwrite })
            }
            pending={mutations.copyFromMonth.isPending}
          />
          <OverridesSummary
            budget={budget}
            periodKey={periodForWrite}
            currency={currency}
            onRevert={(target) => mutations.removeTarget.mutate(target.id)}
          />
        </div>
      </div>
    );
  }

  return (
    <div className="max-w-2xl space-y-4">
      <BudgetSummary budget={budget} currency={currency} mode={mode} />
      {groupSection}
      {incomePanel}
      <BudgetTotalsPanel totals={budget.computed.totals} currency={currency} />
    </div>
  );
}

function BudgetSummary({
  budget,
  currency,
  mode,
}: {
  budget: BudgetSnapshot;
  currency: string;
  mode: BudgetEditorMode;
}) {
  const totals = budget.computed.totals;
  const groupRows = budget.computed.groupRows;
  // Spending budgets and savings goals both take a share of income.
  const planned = totalAllocation(totals);
  const income = totals.incomePlanned;
  const denominator = income > 0 ? income : planned;
  const allocatedPct = denominator > 0 ? planned / denominator : 0;
  const fullyAllocated = income > 0 && Math.abs(income - planned) < 0.01;
  const overAllocated = income > 0 && planned > income;
  const hasPlan = planned > 0;
  const { t } = useTranslation();
  const numberFormatting = useNumberFormatting();
  const headingLabel =
    mode === "setup"
      ? t("spending:budgetEditor.defaultMonthlyPlan")
      : t("spending:budgetEditor.monthlyPlan");

  return (
    <section className={cn(cardSurfaceClassName, "overflow-hidden p-3 sm:p-4")}>
      <div className="flex items-center justify-between gap-3">
        <div className="min-w-0">
          <div className="text-muted-foreground text-2xs font-semibold tracking-[0.08em] uppercase">
            {headingLabel}
          </div>
          <div className="mt-0.5 flex items-baseline gap-1.5">
            <span className="text-foreground truncate text-lg font-semibold tracking-tight tabular-nums sm:text-xl">
              <PrivacyAmount value={planned} currency={currency} />
            </span>
            {income > 0 && (
              <span className="text-muted-foreground text-2xs truncate">
                / <PrivacyAmount value={income} currency={currency} />
              </span>
            )}
          </div>
        </div>
        <div
          className={cn(
            badgeVariants({
              variant: fullyAllocated
                ? "success-subtle"
                : overAllocated
                  ? "destructive-subtle"
                  : "secondary",
            }),
            "text-2xs",
            !fullyAllocated && !overAllocated && "bg-muted/60 text-muted-foreground",
          )}
        >
          {fullyAllocated ? (
            <Icons.Check className="h-3 w-3" />
          ) : overAllocated ? (
            <Icons.AlertCircle className="h-3 w-3" />
          ) : null}
          <span className="tabular-nums">
            {numberFormatting.formatPercent(allocatedPct, { digits: 0 })}
          </span>
        </div>
      </div>

      <SegmentedGroupBar groupRows={groupRows} total={planned} hasPlan={hasPlan} />

      {/* Up to three columns on large screens, but none under 10rem, so larger
          text drops to two before the amounts are cut. */}
      <div className="mt-2.5 grid grid-cols-1 gap-x-4 gap-y-0.5 sm:grid-cols-2 lg:grid-cols-[repeat(auto-fit,minmax(max(10rem,calc((100%-2rem)/3)),1fr))]">
        {groupRows.map((row) => (
          <GroupSummaryCell
            key={row.group.id}
            row={row}
            currency={currency}
            denominator={denominator}
          />
        ))}
      </div>
    </section>
  );
}

function BudgetFxNote({ budget, currency }: { budget: BudgetSnapshot; currency: string }) {
  const { t } = useTranslation();
  if (!budget.computed.fxAsOf) return null;

  return (
    <div className="border-border/60 bg-muted/30 text-muted-foreground rounded-lg border px-3 py-2 text-xs">
      {t("spending:budgetEditor.fxNote", { currency, asOf: budget.computed.fxAsOf })}
    </div>
  );
}

function SegmentedGroupBar({
  groupRows,
  total,
  hasPlan,
}: {
  groupRows: BudgetGroupRow[];
  total: number;
  hasPlan: boolean;
}) {
  const { t } = useTranslation();
  if (!hasPlan) {
    return (
      <div className="bg-muted/40 mt-3 h-1.5 rounded-full">
        <div className="sr-only">{t("spending:budgetEditor.noBudgetAllocated")}</div>
      </div>
    );
  }

  const visibleRows = groupRows.filter((row) => groupAllocation(row) > 0);

  return (
    <div className="bg-muted/40 mt-3 flex h-1.5 overflow-hidden rounded-full">
      {visibleRows.map((row) => (
        <div
          key={row.group.id}
          className="min-w-[3px] transition-all"
          style={{
            width: `${Math.max(1, safePercent(groupAllocation(row), total) * 100)}%`,
            backgroundColor: row.group.color ?? SPENDING_THEME.deep,
          }}
        />
      ))}
    </div>
  );
}

function GroupSummaryCell({
  row,
  currency,
  denominator,
}: {
  row: BudgetGroupRow;
  currency: string;
  denominator: number;
}) {
  const numberFormatting = useNumberFormatting();
  const { t } = useTranslation();
  const accent = row.group.color ?? SPENDING_THEME.deep;
  const allocation = groupAllocation(row);
  const pct = safePercent(allocation, denominator);
  return (
    <div className="flex min-w-0 items-center gap-2 py-0.5">
      <span
        className="h-1.5 w-1.5 shrink-0 rounded-full"
        style={{ backgroundColor: accent }}
        aria-hidden
      />
      <span className="text-foreground min-w-0 flex-1 truncate text-xs">
        {getBudgetGroupLabel(t, row.group.id, row.group.name)}
      </span>
      <span className="text-muted-foreground text-2xs w-8 shrink-0 text-end tabular-nums">
        {numberFormatting.formatPercent(pct, { digits: 0 })}
      </span>
      <span className="text-foreground shrink-0 text-xs font-medium tabular-nums">
        <PrivacyAmount value={allocation} currency={currency} />
      </span>
    </div>
  );
}

/** Amount against a group's budget or goal; the text wraps under the bar. */
function GroupProgress({
  label,
  value,
  total,
  accent,
  currency,
}: {
  label?: string;
  value: number;
  total: number;
  accent: string;
  currency: string;
}) {
  const pct = safePercent(Math.max(0, value), total);
  return (
    <div className="mt-0.5 flex flex-wrap items-center gap-x-1.5 gap-y-0.5">
      <div className="bg-muted/40 h-1 w-16 shrink-0 overflow-hidden rounded-full sm:w-20">
        <div
          className="h-full rounded-full transition-all"
          style={{ width: `${Math.min(100, pct * 100)}%`, backgroundColor: accent }}
        />
      </div>
      <span className="text-muted-foreground text-2xs tabular-nums">
        {label && <span className="me-1">{label}</span>}
        <PrivacyAmount value={value} currency={currency} /> /{" "}
        <PrivacyAmount value={total} currency={currency} />
      </span>
    </div>
  );
}

interface CategoryPoolEntry {
  category: BudgetCategoryRow;
  fromGroupId: string | null;
  fromGroupName: string | null;
}

function GroupBudgetSection({
  row,
  groups,
  targets,
  rolloverSettings,
  currency,
  periodKey,
  monthMode,
  mode,
  categoryPool,
  canDelete,
  deletePending,
  rolloverPending,
  onSaveGroupBuffer,
  onSaveCategoryTarget,
  onSaveCategoryPacing,
  onDeleteOverride,
  onMoveCategory,
  onUpdateGroup,
  onDeleteGroup,
  onSaveGroupRollover,
  onRemoveGroupRollover,
  onToggleCategoryRollover,
}: {
  row: BudgetGroupRow;
  groups: BudgetGroup[];
  targets: BudgetTarget[];
  rolloverSettings: BudgetRolloverSetting[];
  currency: string;
  periodKey: string;
  monthMode: boolean;
  mode: BudgetEditorMode;
  categoryPool: CategoryPoolEntry[];
  canDelete: boolean;
  deletePending: boolean;
  rolloverPending: boolean;
  onSaveGroupBuffer: (row: BudgetGroupRow, amount: string) => void;
  onSaveCategoryTarget: (row: BudgetCategoryRow, amount: string) => void;
  onSaveCategoryPacing: SaveCategoryPacing;
  onDeleteOverride: (target: BudgetTarget | undefined) => void;
  onMoveCategory: (category: BudgetCategoryRow, groupId: string) => void;
  onUpdateGroup: (patch: { name?: string; color?: string | null; icon?: string | null }) => void;
  onDeleteGroup: (reassignToGroupId: string) => void;
  onSaveGroupRollover: (enabled: boolean, startingBalance?: string) => void;
  onRemoveGroupRollover: (id: string, onSuccess: () => void) => void;
  onToggleCategoryRollover: (row: BudgetCategoryRow, enabled: boolean) => void;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [editOpen, setEditOpen] = useState(false);
  const [confirmDeleteOpen, setConfirmDeleteOpen] = useState(false);
  const [confirmRemoveRolloverOpen, setConfirmRemoveRolloverOpen] = useState(false);
  const groupOverride = findGroupBufferTarget(targets, periodKey, row.group.id);
  const groupRollover = findGroupRollover(rolloverSettings, row.group.id);
  const destinations = groups.filter(
    (group) => group.id !== row.group.id && !findGroupRollover(rolloverSettings, group.id)?.enabled,
  );
  const [deleteDestination, setDeleteDestination] = useState("");
  const selectedDestination = destinations.find((group) => group.id === deleteDestination);

  const accent = row.group.color ?? SPENDING_THEME.deep;
  // A group lists categories; spending and savings in it are shown apart.
  const hasSavings = row.categories.some((c) => c.taxonomyId === SAVINGS_TAXONOMY);
  const hasSpending =
    !hasSavings || row.buffer > 0 || row.categories.some((c) => c.taxonomyId !== SAVINGS_TAXONOMY);
  const totalSuffix =
    mode === "setup"
      ? t("spending:budgetEditor.perDefaultMonth")
      : t("spending:budgetEditor.perMonth");

  return (
    <section className={cn(cardSurfaceClassName, "overflow-hidden")}>
      <div className="flex items-center gap-2 px-3 py-2 sm:gap-3 sm:px-4">
        <button
          type="button"
          onClick={() => setOpen((v) => !v)}
          className="text-muted-foreground hover:text-foreground -ms-1 flex h-6 w-6 shrink-0 items-center justify-center rounded transition-colors"
          aria-label={
            open ? t("spending:budgetEditor.collapseGroup") : t("spending:budgetEditor.expandGroup")
          }
          aria-expanded={open}
        >
          <Icons.ChevronRight
            className={cn(
              "h-3.5 w-3.5 transition-transform",
              open ? "rotate-90" : "rtl:rotate-180",
            )}
          />
        </button>

        <button
          type="button"
          onClick={() => mode === "setup" && setEditOpen(true)}
          disabled={mode !== "setup"}
          className="ring-offset-background focus-visible:ring-ring flex h-7 w-7 shrink-0 items-center justify-center rounded-md transition-transform focus-visible:ring-2 focus-visible:ring-offset-2 focus-visible:outline-none enabled:hover:scale-105 disabled:cursor-default disabled:hover:scale-100"
          style={{ backgroundColor: tint(accent, 0.12), color: accent }}
          aria-label={
            mode === "setup"
              ? t("spending:budgetEditor.editGroupName", {
                  name: getBudgetGroupLabel(t, row.group.id, row.group.name),
                })
              : getBudgetGroupLabel(t, row.group.id, row.group.name)
          }
        >
          <CategoryIcon icon={row.group.icon ?? null} className="h-3.5 w-3.5" />
        </button>

        {mode === "setup" && (
          <GroupEditDialog
            group={row.group}
            color={accent}
            open={editOpen}
            onOpenChange={setEditOpen}
            onUpdate={onUpdateGroup}
            rolloverEnabled={groupRollover?.enabled ?? false}
            rolloverStartingBalance={groupRollover?.startingBalance ?? "0"}
            onSaveRollover={onSaveGroupRollover}
          />
        )}

        <button
          type="button"
          onClick={() => setOpen((v) => !v)}
          className="min-w-0 flex-1 text-start"
        >
          <div className="text-foreground truncate text-sm font-semibold">
            {getBudgetGroupLabel(t, row.group.id, row.group.name)}
          </div>
          {hasSpending && (
            <GroupProgress
              value={row.actual}
              total={row.plannedTotal}
              accent={accent}
              currency={currency}
            />
          )}
          {hasSavings && (
            <GroupProgress
              label={t("spending:budgetEditor.saved")}
              value={row.savingsActual}
              total={row.savingsTargetTotal}
              accent={accent}
              currency={currency}
            />
          )}
        </button>

        <div className="text-end">
          <div className="text-sm font-semibold tabular-nums">
            <PrivacyAmount value={groupAllocation(row)} currency={currency} />
          </div>
          <div className="text-muted-foreground text-2xs tracking-wide uppercase">
            {totalSuffix}
          </div>
        </div>

        {mode === "setup" && (
          <DropdownMenu>
            <DropdownMenuTrigger
              render={
                <Button
                  variant="ghost"
                  size="sm"
                  className="text-muted-foreground hover:text-foreground h-7 w-7 shrink-0 p-0"
                  aria-label={t("spending:budgetEditor.groupActions")}
                />
              }
            >
              <Icons.MoreVertical className="h-4 w-4" />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-48">
              <DropdownMenuGroup>
                <DropdownMenuLabel className="text-muted-foreground/70 text-2xs font-normal tracking-wide uppercase">
                  {t("spending:budgetEditor.categoryCount", { count: row.categories.length })}
                </DropdownMenuLabel>
                <DropdownMenuSeparator />
                <DropdownMenuItem
                  closeOnClick={false}
                  onClick={() => {
                    setEditOpen(true);
                  }}
                  className="text-xs"
                >
                  <Icons.Pencil className="me-2 h-3.5 w-3.5" />
                  {t("common:edit")}
                </DropdownMenuItem>
                <DropdownMenuItem
                  closeOnClick={false}
                  disabled={rolloverPending}
                  onClick={() => {
                    onSaveGroupRollover(!groupRollover?.enabled);
                  }}
                  className="text-xs"
                >
                  <Icons.Refresh className="me-2 h-3.5 w-3.5" />
                  <span className="flex-1">{t("spending:budgetEditor.groupRollover")}</span>
                  <span className="text-muted-foreground text-2xs">
                    {groupRollover?.enabled
                      ? t("spending:budgetEditor.on")
                      : t("spending:budgetEditor.off")}
                  </span>
                </DropdownMenuItem>
                {groupRollover && (
                  <DropdownMenuItem
                    closeOnClick={false}
                    disabled={rolloverPending}
                    onClick={() => setConfirmRemoveRolloverOpen(true)}
                    className="text-destructive focus:text-destructive text-xs"
                  >
                    <Icons.Trash className="me-2 h-3.5 w-3.5" />
                    {t("spending:budgetEditor.removeGroupRollover")}
                  </DropdownMenuItem>
                )}
                <DropdownMenuSeparator />
                <DropdownMenuItem
                  disabled={!canDelete}
                  closeOnClick={false}
                  onClick={() => {
                    if (canDelete) {
                      setDeleteDestination("");
                      setConfirmDeleteOpen(true);
                    }
                  }}
                  className="text-destructive focus:text-destructive text-xs"
                >
                  <Icons.Trash className="me-2 h-3.5 w-3.5" />
                  {t("spending:budgetEditor.deleteGroup")}
                </DropdownMenuItem>
              </DropdownMenuGroup>
            </DropdownMenuContent>
          </DropdownMenu>
        )}
      </div>

      {mode === "setup" && (
        <RolloverRemovalDialog
          name={getBudgetGroupLabel(t, row.group.id, row.group.name)}
          settingId={groupRollover?.id}
          open={confirmRemoveRolloverOpen}
          onOpenChange={setConfirmRemoveRolloverOpen}
          pending={rolloverPending}
          onRemove={onRemoveGroupRollover}
        />
      )}

      {mode === "setup" && (
        <AlertDialog open={confirmDeleteOpen} onOpenChange={setConfirmDeleteOpen}>
          <AlertDialogContent>
            <AlertDialogHeader>
              <AlertDialogTitle>
                {t("spending:budgetEditor.deleteGroupTitle", {
                  name: getBudgetGroupLabel(t, row.group.id, row.group.name),
                })}
              </AlertDialogTitle>
              <AlertDialogDescription>
                {t("spending:budgetEditor.deleteGroupDescription")}
              </AlertDialogDescription>
            </AlertDialogHeader>
            {groupRollover && (
              <p className="text-destructive text-sm">
                {t("spending:budgetEditor.deleteGroupRollover")}
              </p>
            )}
            <Select
              value={selectedDestination?.id ?? null}
              onValueChange={(value) => setDeleteDestination(value ?? "")}
              items={destinations.map((group) => ({
                value: group.id,
                label: getBudgetGroupLabel(t, group.id, group.name),
              }))}
            >
              <SelectTrigger aria-label={t("spending:budgetEditor.moveToGroup")} className="w-full">
                <SelectValue placeholder={t("spending:budgetEditor.moveToGroup")} />
              </SelectTrigger>
              <SelectContent>
                {destinations.map((group) => (
                  <SelectItem key={group.id} value={group.id}>
                    {getBudgetGroupLabel(t, group.id, group.name)}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            {groups.some(
              (group) =>
                group.id !== row.group.id && findGroupRollover(rolloverSettings, group.id)?.enabled,
            ) && (
              <p className="text-muted-foreground text-sm">
                {t("spending:budgetEditor.deleteGroupDestinationRollover")}
              </p>
            )}
            <AlertDialogFooter>
              <AlertDialogCancel>{t("common:cancel")}</AlertDialogCancel>
              <AlertDialogAction
                onClick={(event) => {
                  event.preventBaseUIHandler();
                  if (selectedDestination) onDeleteGroup(selectedDestination.id);
                  setConfirmDeleteOpen(false);
                }}
                disabled={deletePending || !!groupRollover || !selectedDestination}
                variant="destructive"
              >
                {deletePending ? t("spending:budgetEditor.deleting") : t("common:delete")}
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
      )}

      {open && (
        <div className="border-border/30 border-t">
          <GroupBufferLine
            row={row}
            target={groupOverride}
            monthMode={monthMode}
            mode={mode}
            onSaveGroupBuffer={onSaveGroupBuffer}
            onDeleteOverride={onDeleteOverride}
          />
          {row.categories.map((category) => (
            <BudgetCategoryLine
              key={`${category.taxonomyId}:${category.categoryId}`}
              row={category}
              groups={groups}
              target={findCategoryTarget(
                targets,
                periodKey,
                category.taxonomyId,
                category.categoryId,
              )}
              currency={currency}
              groupTotal={groupAllocation(row)}
              monthMode={monthMode}
              mode={mode}
              rolloverEnabled={findCategoryRollover(rolloverSettings, category)?.enabled ?? false}
              rolloverId={findCategoryRollover(rolloverSettings, category)?.id}
              rolloverPending={rolloverPending}
              onRemoveRollover={onRemoveGroupRollover}
              groupRolloverEnabled={groupRollover?.enabled ?? false}
              onSaveTarget={onSaveCategoryTarget}
              onSavePacing={onSaveCategoryPacing}
              onDeleteOverride={onDeleteOverride}
              onMoveCategory={onMoveCategory}
              onToggleRollover={onToggleCategoryRollover}
            />
          ))}
          {mode === "setup" && (
            <AddCategoryRow
              groupId={row.group.id}
              groupName={row.group.name}
              pool={categoryPool.filter((entry) => entry.fromGroupId !== row.group.id)}
              onMoveCategory={onMoveCategory}
            />
          )}
        </div>
      )}
    </section>
  );
}

function AddCategoryRow({
  groupId,
  groupName,
  pool,
  onMoveCategory,
}: {
  groupId: string;
  groupName: string;
  pool: CategoryPoolEntry[];
  onMoveCategory: (category: BudgetCategoryRow, groupId: string) => void;
}) {
  const { t } = useTranslation();
  const isMobile = useIsMobile();
  const [open, setOpen] = useState(false);
  const [pendingMove, setPendingMove] = useState<CategoryPoolEntry | null>(null);
  const groupLabel = getBudgetGroupLabel(t, groupId, groupName);
  const pendingCategoryLabel = pendingMove
    ? getCategoryLabel(
        t,
        pendingMove.category.taxonomyId,
        pendingMove.category.categoryId,
        pendingMove.category.name,
      )
    : undefined;
  const pendingFromGroupLabel = pendingMove?.fromGroupName
    ? getBudgetGroupLabel(t, pendingMove.fromGroupId ?? "", pendingMove.fromGroupName)
    : undefined;

  const handlePick = (entry: CategoryPoolEntry) => {
    if (entry.fromGroupName) {
      // Always confirm when moving from another group — the source group
      // loses the category, which can shift its allocation surface area.
      setPendingMove(entry);
      setOpen(false);
    } else {
      onMoveCategory(entry.category, groupId);
      setOpen(false);
    }
  };

  const trigger = (
    <button
      type="button"
      className="text-muted-foreground hover:text-foreground hover:bg-muted/40 border-border/40 group flex w-full items-center gap-2 border-t border-dashed px-3 py-2 text-start transition-colors sm:px-4"
    >
      <span className="border-border/50 group-hover:border-foreground/30 flex h-5 w-5 shrink-0 items-center justify-center rounded-md border border-dashed">
        <Icons.Plus className="h-3 w-3" />
      </span>
      <span className="text-xs">{t("spending:budgetEditor.addCategory")}</span>
    </button>
  );

  const emptyState = (
    <div className="text-muted-foreground p-4 text-xs">
      {t("spending:budgetEditor.noOtherCategories")}{" "}
      <Link
        to="/settings/spending/categories?tab=expense"
        className="text-foreground underline-offset-2 hover:underline"
      >
        {t("spending:budgetEditor.manageCategories")}
      </Link>
      .
    </div>
  );

  const list = (
    <div className={cn("overflow-y-auto", isMobile ? "max-h-[55vh]" : "max-h-72")}>
      {pool.map((entry, idx) => {
        const accent = entry.category.color ?? SPENDING_THEME.deep;
        return (
          <button
            key={`${entry.category.taxonomyId}:${entry.category.categoryId}`}
            type="button"
            onClick={() => handlePick(entry)}
            className={cn(
              "active:bg-muted/80 hover:bg-muted/50 flex w-full items-center gap-3 text-start transition-colors",
              isMobile ? "px-4 py-3" : "px-3 py-2",
              idx > 0 && "border-border/40 border-t",
            )}
          >
            <span
              className={cn(
                "flex shrink-0 items-center justify-center rounded-md",
                isMobile ? "h-8 w-8" : "h-6 w-6",
              )}
              style={{ backgroundColor: tint(accent, 0.12), color: accent }}
              aria-hidden
            >
              <CategoryIcon
                icon={entry.category.icon ?? null}
                className={isMobile ? "h-4 w-4" : "h-3.5 w-3.5"}
              />
            </span>
            <div className="min-w-0 flex-1">
              <div className={cn("text-foreground truncate", isMobile ? "text-base" : "text-sm")}>
                {getCategoryLabel(
                  t,
                  entry.category.taxonomyId,
                  entry.category.categoryId,
                  entry.category.name,
                )}
              </div>
              {entry.fromGroupName && (
                <div className="text-muted-foreground truncate text-xs">
                  {t("spending:budgetEditor.fromGroup", {
                    name: getBudgetGroupLabel(t, entry.fromGroupId ?? "", entry.fromGroupName),
                  })}
                </div>
              )}
            </div>
            <Icons.ChevronRight className="text-muted-foreground/60 h-4 w-4 shrink-0 rtl:rotate-180" />
          </button>
        );
      })}
    </div>
  );

  const footer = (
    <Link
      to="/settings/spending/categories?tab=expense"
      className={cn(
        "text-foreground hover:bg-muted/40 active:bg-muted/60 border-border/60 flex w-full items-center gap-3 border-t transition-colors",
        isMobile ? "px-4 py-4" : "px-3 py-2.5 text-sm",
      )}
    >
      <span
        className={cn(
          "border-border bg-muted/40 flex shrink-0 items-center justify-center rounded-md border border-dashed",
          isMobile ? "h-8 w-8" : "h-6 w-6",
        )}
        aria-hidden
      >
        <Icons.Plus className={isMobile ? "h-4 w-4" : "h-3.5 w-3.5"} />
      </span>
      <span className={cn("font-medium", isMobile ? "text-base" : "text-sm")}>
        {t("spending:budgetEditor.createNewCategory")}
      </span>
    </Link>
  );

  return (
    <>
      {isMobile ? (
        <Sheet open={open} onOpenChange={setOpen}>
          <SheetTrigger render={trigger} />
          <SheetContent
            side="bottom"
            showCloseButton={false}
            className="mx-1 rounded-t-4xl p-0 pb-6"
          >
            {/* iOS-style drag indicator — backdrop tap and swipe-down dismiss the sheet */}
            <div className="flex justify-center pt-2 pb-1">
              <div className="bg-muted-foreground/30 h-1 w-10 rounded-full" />
            </div>
            <SheetHeader className="px-4 pt-1 pb-3 text-start">
              <SheetTitle className="text-base">
                {t("spending:budgetEditor.addCategoryTo", { name: groupLabel })}
              </SheetTitle>
            </SheetHeader>
            {pool.length === 0 ? (
              emptyState
            ) : (
              <div className="border-border/60 border-t">{list}</div>
            )}
            {pool.length > 0 && footer}
          </SheetContent>
        </Sheet>
      ) : (
        <Popover open={open} onOpenChange={setOpen}>
          <PopoverTrigger render={trigger} />
          <PopoverContent className="w-72 p-0" align="start">
            {pool.length === 0 ? (
              emptyState
            ) : (
              <>
                <div className="text-muted-foreground border-border/60 text-2xs border-b px-3 py-2 font-medium tracking-widest uppercase">
                  {t("spending:budgetEditor.moveExistingCategory")}
                </div>
                {list}
                {footer}
              </>
            )}
          </PopoverContent>
        </Popover>
      )}

      <AlertDialog
        open={pendingMove !== null}
        onOpenChange={(o) => {
          if (!o) setPendingMove(null);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {t("spending:budgetEditor.moveCategoryTitle", {
                name: pendingCategoryLabel,
                group: groupLabel,
              })}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {t("spending:budgetEditor.moveCategoryBody", {
                name: pendingCategoryLabel,
                from: pendingFromGroupLabel,
                group: groupLabel,
              })}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t("common:cancel")}</AlertDialogCancel>
            <AlertDialogAction
              onClick={() => {
                if (pendingMove) {
                  onMoveCategory(pendingMove.category, groupId);
                  setPendingMove(null);
                }
              }}
            >
              {t("spending:budgetEditor.moveCategory")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}

interface GroupEditDialogProps {
  group: BudgetGroup;
  color: string;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onUpdate: (patch: { name?: string; color?: string | null; icon?: string | null }) => void;
  rolloverEnabled: boolean;
  rolloverStartingBalance: string;
  onSaveRollover: (enabled: boolean, startingBalance?: string) => void;
}

function GroupEditDialog(props: GroupEditDialogProps) {
  return (
    <Dialog open={props.open} onOpenChange={props.onOpenChange}>
      <DialogContent className="sm:max-w-md">
        {/* Mount the body only when open so its useState initializes from the
            current props each time — kills the prop-to-state mirror effect. */}
        {props.open && <GroupEditDialogBody {...props} />}
      </DialogContent>
    </Dialog>
  );
}

function GroupEditDialogBody({
  group,
  color,
  onOpenChange,
  onUpdate,
  rolloverEnabled,
  rolloverStartingBalance,
  onSaveRollover,
}: GroupEditDialogProps) {
  const { t } = useTranslation();
  const [draftName, setDraftName] = useState(group.name);
  const [draftColor, setDraftColor] = useState(color);
  const [draftIcon, setDraftIcon] = useState<string | null>(group.icon ?? null);
  const [draftRollover, setDraftRollover] = useState(rolloverEnabled);
  const startingBalanceDraft = useNumericDraft(Number(rolloverStartingBalance));

  const handleSave = () => {
    const balance = startingBalanceDraft.read();
    if (draftRollover && balance.status === "invalid") return;

    const patch: { name?: string; color?: string | null; icon?: string | null } = {};
    const trimmedName = draftName.trim();
    if (trimmedName && trimmedName !== group.name) patch.name = trimmedName;
    if (draftColor !== color) patch.color = draftColor;
    if ((draftIcon ?? null) !== (group.icon ?? null)) patch.icon = draftIcon;
    if (Object.keys(patch).length > 0) onUpdate(patch);

    const startingBalance = String(balance.status === "valid" ? balance.value : 0);
    const balanceChanged = draftRollover && startingBalance !== rolloverStartingBalance;
    if (draftRollover !== rolloverEnabled || balanceChanged) {
      onSaveRollover(draftRollover, draftRollover ? startingBalance : undefined);
    }
    onOpenChange(false);
  };

  return (
    <>
      <DialogHeader>
        <DialogTitle className="flex items-center gap-2 text-base">
          <span
            className="flex h-7 w-7 items-center justify-center rounded-md"
            style={{ backgroundColor: tint(draftColor, 0.12), color: draftColor }}
          >
            <CategoryIcon icon={draftIcon} className="h-4 w-4" />
          </span>
          {t("spending:budgetEditor.editGroup")}
        </DialogTitle>
      </DialogHeader>

      <div className="space-y-4 py-2">
        <div className="space-y-1.5">
          <label className="text-muted-foreground text-2xs font-semibold tracking-wide uppercase">
            {t("common:name")}
          </label>
          <div className="bg-muted/60 border-border/60 focus-within:ring-ring/50 flex h-9 items-center rounded-md border px-3 transition-shadow focus-within:ring-2">
            <input
              type="text"
              aria-label={t("common:name")}
              value={draftName}
              onChange={(event) => setDraftName(event.target.value)}
              onKeyDown={(event) => {
                if (isKeyboardEventComposing(event.nativeEvent)) return;

                if (event.key === "Enter") handleSave();
              }}
              className="text-foreground placeholder:text-muted-foreground/50 w-full bg-transparent text-sm outline-none"
              autoFocus
            />
          </div>
        </div>

        <div className="space-y-1.5">
          <label className="text-muted-foreground text-2xs font-semibold tracking-wide uppercase">
            {t("spending:category.color")}
          </label>
          <GroupColorSwatchGrid value={draftColor} onChange={setDraftColor} />
        </div>

        <div className="space-y-1.5">
          <label className="text-muted-foreground text-2xs font-semibold tracking-wide uppercase">
            {t("spending:category.icon")}
          </label>
          <IconPicker value={draftIcon} accent={draftColor} onChange={setDraftIcon} />
        </div>

        <div className="border-border/40 space-y-2 border-t pt-3">
          <div className="flex items-start justify-between gap-3">
            <div className="min-w-0 space-y-0.5">
              <div className="text-foreground text-sm font-medium">
                {t("spending:budgetEditor.monthlyRollover")}
              </div>
              <p className="text-muted-foreground text-2xs leading-snug">
                {t("spending:budgetEditor.rolloverDesc")}
              </p>
            </div>
            <Switch
              checked={draftRollover}
              onCheckedChange={setDraftRollover}
              aria-label={t("spending:budgetEditor.enableRollover")}
            />
          </div>
          {draftRollover && (
            <div className="flex items-center justify-between gap-3 pt-1">
              <label htmlFor="rollover-starting-balance" className="text-muted-foreground text-2xs">
                {t("spending:budgetEditor.startingBalance")}
              </label>
              <div className="w-30">
                <input
                  id="rollover-starting-balance"
                  type="text"
                  inputMode="decimal"
                  {...startingBalanceDraft.inputProps}
                  placeholder="0"
                  className="bg-background border-input focus-visible:ring-ring/40 text-foreground placeholder:text-muted-foreground/70 h-8 w-full rounded-md border px-2 text-end text-xs tabular-nums outline-none focus-visible:ring-2"
                />
              </div>
            </div>
          )}
        </div>
      </div>

      <DialogFooter className="gap-2">
        <Button variant="ghost" size="sm" onClick={() => onOpenChange(false)}>
          {t("common:cancel")}
        </Button>
        <Button size="sm" onClick={handleSave} disabled={!draftName.trim()}>
          {t("common:save")}
        </Button>
      </DialogFooter>
    </>
  );
}

function RolloverRemovalDialog({
  name,
  settingId,
  open,
  onOpenChange,
  pending,
  onRemove,
}: {
  name: string;
  settingId: string | undefined;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  pending: boolean;
  onRemove: (id: string, onSuccess: () => void) => void;
}) {
  const { t } = useTranslation();
  return (
    <AlertDialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!pending) onOpenChange(nextOpen);
      }}
    >
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>
            {t("spending:budgetEditor.removeGroupRolloverTitle", { name })}
          </AlertDialogTitle>
          <AlertDialogDescription>
            {t("spending:budgetEditor.removeGroupRolloverDescription")}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel disabled={pending}>{t("common:cancel")}</AlertDialogCancel>
          <AlertDialogAction
            onClick={(event) => {
              event.preventBaseUIHandler();
              if (settingId && !pending) onRemove(settingId, () => onOpenChange(false));
            }}
            disabled={pending || !settingId}
            variant="destructive"
          >
            {t("common:remove")}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}

function BudgetCategoryLine({
  row,
  groups,
  target,
  currency,
  groupTotal,
  monthMode,
  mode,
  rolloverEnabled,
  rolloverId,
  rolloverPending,
  onRemoveRollover,
  groupRolloverEnabled,
  onSaveTarget,
  onSavePacing,
  onDeleteOverride,
  onMoveCategory,
  onToggleRollover,
}: {
  row: BudgetCategoryRow;
  groups: BudgetGroup[];
  target: BudgetTarget | undefined;
  currency: string;
  groupTotal: number;
  monthMode: boolean;
  mode: BudgetEditorMode;
  rolloverEnabled: boolean;
  rolloverId: string | undefined;
  rolloverPending: boolean;
  onRemoveRollover: (id: string, onSuccess: () => void) => void;
  groupRolloverEnabled: boolean;
  onSaveTarget: (row: BudgetCategoryRow, amount: string) => void;
  onSavePacing: SaveCategoryPacing;
  onDeleteOverride: (target: BudgetTarget | undefined) => void;
  onMoveCategory: (category: BudgetCategoryRow, groupId: string) => void;
  onToggleRollover: (row: BudgetCategoryRow, enabled: boolean) => void;
}) {
  const { t } = useTranslation();
  const [confirmRemoveRolloverOpen, setConfirmRemoveRolloverOpen] = useState(false);
  const numberFormatting = useNumberFormatting();
  const accent = row.color ?? SPENDING_THEME.deep;
  const hasOverride = monthMode && !!target;
  // A savings target is a goal: going past it is ahead, never over budget,
  // and its rollover stays its own when the group rolls over.
  const isGoal = row.taxonomyId === SAVINGS_TAXONOMY;
  const rolloverIsGroupWide = groupRolloverEnabled && !isGoal;
  // With rollover on, last month's carry adds to (or, when negative, takes
  // from) this month's target, so the row measures against what's available:
  // budget left for an expense, still to save for a goal.
  const carry = monthMode && row.rolloverEnabled ? row.rolloverIn : 0;
  const showsCarry = carry !== 0;
  const available = row.target + carry;
  const overBudget =
    !isGoal && (showsCarry ? row.remaining < 0 : row.target > 0 && row.actual > row.target);
  const sharePct = safePercent(row.target, groupTotal);
  const usagePct =
    showsCarry && available <= 0
      ? Number(row.actual > 0)
      : Math.min(1, safePercent(row.actual, available));
  const remainingLabel = isGoal
    ? row.remaining > 0
      ? t("spending:budgetEditor.toGo")
      : t("spending:budgetEditor.ahead")
    : row.remaining < 0
      ? t("spending:budgetEditor.over")
      : t("spending:budgetEditor.left");

  return (
    <div className="group/row hover:bg-muted/15 flex items-center gap-2 px-3 py-1.5 text-xs transition-colors sm:gap-3 sm:px-4">
      <span
        className="flex h-5 w-5 shrink-0 items-center justify-center rounded-md"
        style={{ backgroundColor: tint(accent, 0.12), color: accent }}
        aria-hidden
      >
        <CategoryIcon icon={row.icon ?? null} className="h-3 w-3" />
      </span>
      <span className="min-w-0 flex-1">
        <span className="text-foreground block truncate">
          {getCategoryLabel(t, row.taxonomyId, row.categoryId, row.name)}
        </span>
        {showsCarry && (
          <span className="text-muted-foreground text-2xs flex flex-wrap items-center gap-x-1 tabular-nums">
            <Icons.Refresh className="h-2.5 w-2.5 shrink-0" aria-hidden />
            <span>
              <PrivacyAmount value={carry} currency={currency} />{" "}
              {t("spending:budgetEditor.carriedIn")}
            </span>
            <span aria-hidden>·</span>
            <span className={cn(overBudget && "text-destructive")}>
              <PrivacyAmount value={Math.abs(row.remaining)} currency={currency} /> {remainingLabel}
            </span>
          </span>
        )}
      </span>

      {/* A savings goal has no pace, so it gets no pacing control; the spacer
          keeps its amount aligned with the spending rows. */}
      {isGoal ? (
        <span aria-hidden className="w-5 shrink-0" />
      ) : (
        <BudgetPacingPopover
          categoryName={getCategoryLabel(t, row.taxonomyId, row.categoryId, row.name)}
          pacing={row.pacing}
          dueDay={row.dueDay}
          onSave={(pacing, dueDay) => onSavePacing(row, target, pacing, dueDay)}
        />
      )}

      <div className="relative w-20 shrink-0">
        <AmountInput value={row.target} onCommit={(value) => onSaveTarget(row, value)} />
        {hasOverride && (
          <Tooltip>
            <TooltipTrigger
              render={
                <button
                  type="button"
                  onClick={() => onDeleteOverride(target)}
                  className="bg-warning-subtle text-warning-subtle-foreground hover:bg-warning-subtle/70 border-background absolute -end-1 -top-1 flex h-3.5 w-3.5 items-center justify-center rounded-full border transition-colors"
                  aria-label={t("spending:budgetEditor.revertOverride")}
                />
              }
            >
              <Icons.X className="h-2 w-2" />
            </TooltipTrigger>
            <TooltipContent side="top" sideOffset={4} className="text-xs">
              {t("spending:budgetEditor.monthOverrideRevert")}
            </TooltipContent>
          </Tooltip>
        )}
      </div>

      <span className="text-muted-foreground text-2xs hidden w-8 shrink-0 text-end tabular-nums sm:inline">
        {numberFormatting.formatPercent(sharePct, { digits: 0 })}
      </span>

      <Tooltip>
        <TooltipTrigger
          render={
            <div className="bg-muted/50 hidden h-1 w-14 shrink-0 overflow-hidden rounded-full sm:block" />
          }
        >
          <div
            className="h-full rounded-full transition-all"
            style={{
              width: `${usagePct * 100}%`,
              backgroundColor: overBudget ? "var(--destructive)" : accent,
            }}
          />
        </TooltipTrigger>
        <TooltipContent side="top" sideOffset={4} className="text-xs">
          <PrivacyAmount value={row.actual} currency={currency} />{" "}
          {isGoal ? t("spending:budgetEditor.savedOf") : t("spending:budgetEditor.spentOf")}{" "}
          <PrivacyAmount value={available} currency={currency} />{" "}
          {t("spending:budgetEditor.ofGroup", {
            pct: numberFormatting.formatPercent(sharePct, { digits: 0 }),
          })}
        </TooltipContent>
      </Tooltip>

      <DropdownMenu>
        <DropdownMenuTrigger
          render={
            <Button
              variant="ghost"
              size="sm"
              className="text-muted-foreground hover:text-foreground h-6 w-6 shrink-0 p-0"
              aria-label={t("spending:budgetEditor.rowOptions")}
            />
          }
        >
          <Icons.MoreHorizontal className="h-3.5 w-3.5" />
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="w-52">
          {mode === "setup" && (
            <>
              <DropdownMenuRadioGroup
                value={row.groupId ?? ""}
                onValueChange={(value) => onMoveCategory(row, value)}
              >
                <DropdownMenuLabel className="text-2xs font-semibold tracking-wide uppercase">
                  {t("spending:budgetEditor.moveToGroup")}
                </DropdownMenuLabel>
                {groups.map((group) => (
                  <DropdownMenuRadioItem key={group.id} value={group.id} className="text-xs">
                    <span className="flex items-center gap-2">
                      <span
                        className="h-2 w-2 rounded-full"
                        style={{ backgroundColor: group.color ?? SPENDING_THEME.deep }}
                      />
                      {getBudgetGroupLabel(t, group.id, group.name)}
                    </span>
                  </DropdownMenuRadioItem>
                ))}
              </DropdownMenuRadioGroup>
              <DropdownMenuSeparator />
              <DropdownMenuItem
                disabled={rolloverIsGroupWide || rolloverPending}
                closeOnClick={false}
                onClick={() => {
                  onToggleRollover(row, !rolloverEnabled);
                }}
                className="text-xs"
              >
                <Icons.Refresh className="me-2 h-3.5 w-3.5" />
                <span className="flex-1">{t("spending:budgetEditor.rollover")}</span>
                <span className="text-muted-foreground text-2xs">
                  {rolloverIsGroupWide
                    ? t("spending:budgetEditor.groupWide")
                    : rolloverEnabled
                      ? t("spending:budgetEditor.on")
                      : t("spending:budgetEditor.off")}
                </span>
              </DropdownMenuItem>
              {rolloverId && (
                <DropdownMenuItem
                  closeOnClick={false}
                  disabled={rolloverPending}
                  onClick={() => setConfirmRemoveRolloverOpen(true)}
                  className="text-destructive focus:text-destructive text-xs"
                >
                  <Icons.Trash className="me-2 h-3.5 w-3.5" />
                  {t("spending:budgetEditor.removeGroupRollover")}
                </DropdownMenuItem>
              )}
            </>
          )}
          {hasOverride && (
            <>
              {mode === "setup" && <DropdownMenuSeparator />}
              <DropdownMenuItem
                onClick={() => onDeleteOverride(target)}
                className="text-warning text-xs"
              >
                <Icons.X className="me-2 h-3.5 w-3.5" />
                {t("spending:budgetEditor.revertMonthOverride")}
              </DropdownMenuItem>
            </>
          )}
        </DropdownMenuContent>
      </DropdownMenu>
      {mode === "setup" && (
        <RolloverRemovalDialog
          name={getCategoryLabel(t, row.taxonomyId, row.categoryId, row.name)}
          settingId={rolloverId}
          open={confirmRemoveRolloverOpen}
          onOpenChange={setConfirmRemoveRolloverOpen}
          pending={rolloverPending}
          onRemove={onRemoveRollover}
        />
      )}
    </div>
  );
}

function GroupBufferLine({
  row,
  target,
  monthMode,
  mode,
  onSaveGroupBuffer,
  onDeleteOverride,
}: {
  row: BudgetGroupRow;
  target: BudgetTarget | undefined;
  monthMode: boolean;
  mode: BudgetEditorMode;
  onSaveGroupBuffer: (row: BudgetGroupRow, amount: string) => void;
  onDeleteOverride: (target: BudgetTarget | undefined) => void;
}) {
  const { t } = useTranslation();
  const numberFormatting = useNumberFormatting();
  const hasOverride = monthMode && !!target;
  const sharePct = safePercent(row.buffer, groupAllocation(row));
  const label =
    mode === "setup"
      ? t("spending:budgetEditor.groupBufferDefault")
      : t("spending:budgetEditor.groupBuffer");
  return (
    <div className="hover:bg-muted/15 flex items-center gap-2 px-3 py-1.5 text-xs sm:gap-3 sm:px-4">
      <span
        className="border-muted-foreground/40 h-4 w-0.5 shrink-0 border-s border-dashed"
        aria-hidden
      />
      <Tooltip>
        <TooltipTrigger render={<span className="text-muted-foreground min-w-0 flex-1 truncate" />}>
          {label}
        </TooltipTrigger>
        <TooltipContent side="top" sideOffset={4} className="max-w-55 text-xs">
          {t("spending:budgetEditor.groupBufferTooltip")}
        </TooltipContent>
      </Tooltip>

      <div className="relative w-20 shrink-0">
        <AmountInput
          value={row.buffer}
          variant="dashed"
          onCommit={(value) => onSaveGroupBuffer(row, value)}
        />
        {hasOverride && (
          <button
            type="button"
            onClick={() => onDeleteOverride(target)}
            className="bg-warning-subtle text-warning-subtle-foreground hover:bg-warning-subtle/70 border-background absolute -end-1 -top-1 flex h-3.5 w-3.5 items-center justify-center rounded-full border transition-colors"
            aria-label={t("spending:budgetEditor.revertOverride")}
          >
            <Icons.X className="h-2 w-2" />
          </button>
        )}
      </div>

      <span className="text-muted-foreground text-2xs hidden w-8 shrink-0 text-end tabular-nums sm:inline">
        {numberFormatting.formatPercent(sharePct, { digits: 0 })}
      </span>
      <span className="hidden w-14 shrink-0 sm:block" aria-hidden />
      <span className="w-6 shrink-0" aria-hidden />
    </div>
  );
}

function IncomeSourcesPanel({
  rows,
  targets,
  currency,
  periodKey,
  monthMode,
  mode,
  onSaveTarget,
  onDeleteOverride,
}: {
  rows: BudgetCategoryRow[];
  targets: BudgetTarget[];
  currency: string;
  periodKey: string;
  monthMode: boolean;
  mode: BudgetEditorMode;
  onSaveTarget: (row: BudgetCategoryRow, amount: string) => void;
  onDeleteOverride: (target: BudgetTarget | undefined) => void;
}) {
  const { t } = useTranslation();
  const title =
    mode === "setup" ? t("spending:budgetEditor.incomeDefaults") : t("spending:cashFlow.income");
  const isMonthly = mode === "monthly";
  const [showAll, setShowAll] = useState(false);

  const { total, nonZeroRows, hiddenCount } = useMemo(() => {
    let sum = 0;
    const nonZero: BudgetCategoryRow[] = [];
    for (const row of rows) {
      sum += row.target;
      if (row.target > 0) nonZero.push(row);
    }
    return { total: sum, nonZeroRows: nonZero, hiddenCount: rows.length - nonZero.length };
  }, [rows]);
  const visibleRows = isMonthly && !showAll ? nonZeroRows : rows;

  return (
    <section className={cn(cardSurfaceClassName, "p-3 sm:p-4")}>
      <div className="flex items-center justify-between">
        <PanelHeader title={title} icon={<Icons.Wallet className="h-3.5 w-3.5" />} />
        {isMonthly && (
          <span className="text-foreground text-xs font-semibold tabular-nums">
            <PrivacyAmount value={total} currency={currency} />
          </span>
        )}
      </div>
      <div className="mt-2 space-y-0.5">
        {rows.length === 0 ? (
          <EmptyPanelLine>{t("spending:budgetEditor.noIncomeCategories")}</EmptyPanelLine>
        ) : visibleRows.length === 0 ? (
          <EmptyPanelLine>{t("spending:budgetEditor.noIncomeThisMonth")}</EmptyPanelLine>
        ) : (
          visibleRows.map((row) => {
            const target = findCategoryTarget(targets, periodKey, row.taxonomyId, row.categoryId);
            const hasOverride = monthMode && !!target;
            return (
              <div key={row.categoryId} className="flex items-center gap-3 py-0.5">
                <div className="min-w-0 flex-1">
                  <div className="text-foreground truncate text-xs">
                    {getCategoryLabel(t, row.taxonomyId, row.categoryId, row.name)}
                  </div>
                  {hasOverride && (
                    <button
                      type="button"
                      onClick={() => onDeleteOverride(target)}
                      className="text-warning hover:text-warning/80 text-2xs underline-offset-4 hover:underline"
                    >
                      {t("spending:budgetEditor.revertOverride")}
                    </button>
                  )}
                </div>
                <div className="w-20 shrink-0">
                  <AmountInput value={row.target} onCommit={(value) => onSaveTarget(row, value)} />
                </div>
              </div>
            );
          })
        )}
      </div>
      {isMonthly && hiddenCount > 0 && (
        <button
          type="button"
          onClick={() => setShowAll((v) => !v)}
          className="text-muted-foreground hover:text-foreground text-2xs mt-1 inline-flex items-center gap-1 underline-offset-4 hover:underline"
        >
          <Icons.Plus className="h-3 w-3" />
          {showAll
            ? t("spending:budgetEditor.hideEmptySources")
            : t("spending:budgetEditor.addSource", { count: hiddenCount })}
        </button>
      )}
      {!isMonthly && (
        <div className="border-border/40 mt-2.5 flex items-center justify-between border-t pt-2.5">
          <span className="text-muted-foreground text-xs">
            {t("spending:budgetEditor.totalDefault")}
          </span>
          <span className="text-sm font-semibold tabular-nums">
            <PrivacyAmount value={total} currency={currency} />
          </span>
        </div>
      )}
    </section>
  );
}

function GroupColorSwatchGrid({
  value,
  onChange,
}: {
  value: string;
  onChange: (color: string) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="grid grid-cols-5 gap-1.5">
      {EXTENDED_PALETTE.map((color) => {
        const isActive = value.toLowerCase() === color.toLowerCase();
        return (
          <button
            key={color}
            type="button"
            onClick={() => onChange(color)}
            className={cn(
              "h-7 w-7 rounded-full border-2 transition-transform hover:scale-110",
              isActive ? "border-foreground" : "border-transparent",
            )}
            style={{ backgroundColor: color }}
            aria-label={t("spending:category.useColor", { color })}
          />
        );
      })}
    </div>
  );
}

function OverridesSummary({
  budget,
  periodKey,
  currency,
  onRevert,
}: {
  budget: BudgetSnapshot;
  periodKey: string;
  currency: string;
  onRevert: (target: BudgetTarget) => void;
}) {
  const { t: tr } = useTranslation();
  // Memoize the two-map build + flatMap so we don't redo the O(n*m) walks on
  // every parent re-render of the budget editor.
  const overrides = useMemo(() => {
    const targets = budget.state.targets;
    const monthTargets = targets.filter((t) => t.periodKey === periodKey);
    if (monthTargets.length === 0) return [];

    const categoryRowByKey = new Map<string, BudgetCategoryRow>();
    for (const row of budget.computed.groupRows) {
      for (const cat of row.categories) {
        categoryRowByKey.set(`${cat.taxonomyId}:${cat.categoryId}`, cat);
      }
    }
    for (const row of budget.computed.incomeRows) {
      categoryRowByKey.set(`${row.taxonomyId}:${row.categoryId}`, row);
    }
    const groupById = new Map(budget.state.groups.map((g) => [g.id, g] as const));

    return monthTargets.flatMap((target) => {
      if (target.targetType === "category" && target.taxonomyId && target.categoryId) {
        const row = categoryRowByKey.get(`${target.taxonomyId}:${target.categoryId}`);
        if (!row) return [];
        const defaultTarget = targets.find(
          (t) =>
            t.periodKey === "default" &&
            t.targetType === "category" &&
            t.taxonomyId === target.taxonomyId &&
            t.categoryId === target.categoryId,
        );
        const defaultAmount = defaultTarget ? Number.parseFloat(defaultTarget.amount) : 0;
        const monthAmount = Number.parseFloat(target.amount) || 0;
        return [
          {
            target,
            name: getCategoryLabel(tr, row.taxonomyId, row.categoryId, row.name),
            color: row.color,
            monthAmount,
            defaultAmount,
          },
        ];
      }
      if (target.targetType === "group_buffer" && target.groupId) {
        const group = groupById.get(target.groupId);
        if (!group) return [];
        const defaultTarget = targets.find(
          (t) =>
            t.periodKey === "default" &&
            t.targetType === "group_buffer" &&
            t.groupId === target.groupId,
        );
        const defaultAmount = defaultTarget ? Number.parseFloat(defaultTarget.amount) : 0;
        const monthAmount = Number.parseFloat(target.amount) || 0;
        return [
          {
            target,
            name: tr("spending:budgetEditor.groupBufferName", {
              name: getBudgetGroupLabel(tr, group.id, group.name),
            }),
            color: group.color,
            monthAmount,
            defaultAmount,
          },
        ];
      }
      return [];
    });
  }, [budget, periodKey, tr]);

  if (overrides.length === 0) return null;

  return (
    <section className={cn(cardSurfaceClassName, "p-3 sm:p-4")}>
      <div className="flex items-center justify-between gap-2">
        <PanelHeader
          title={tr("spending:budgetEditor.overridesTitle", { count: overrides.length })}
          icon={<Icons.Pencil className="h-3.5 w-3.5" />}
        />
        <Button
          size="sm"
          variant="ghost"
          onClick={() => overrides.forEach((o) => onRevert(o.target))}
          className="text-muted-foreground hover:text-foreground text-2xs h-6 gap-1 px-1.5"
        >
          <Icons.X className="h-3 w-3" />
          {tr("spending:budgetEditor.revertAll")}
        </Button>
      </div>
      <div className="mt-2 space-y-2">
        {overrides.map((o) => {
          const delta = o.monthAmount - o.defaultAmount;
          const positive = delta > 0;
          return (
            <div key={o.target.id} className="group/override min-w-0">
              <div className="flex items-center gap-1.5">
                <span
                  className="h-1.5 w-1.5 shrink-0 rounded-full"
                  style={{ backgroundColor: o.color ?? "var(--muted-foreground)" }}
                  aria-hidden
                />
                <span className="text-foreground min-w-0 flex-1 truncate text-xs">{o.name}</span>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  className="text-muted-foreground hover:text-foreground h-5 w-5 shrink-0 p-0 opacity-0 transition-opacity group-hover/override:opacity-100"
                  aria-label={tr("spending:budgetEditor.revertThisOverride")}
                  onClick={() => onRevert(o.target)}
                >
                  <Icons.X className="h-3 w-3" />
                </Button>
              </div>
              <div className="text-2xs mt-0.5 flex items-baseline gap-1.5 ps-3 tabular-nums">
                <span className="text-foreground font-medium">
                  <PrivacyAmount value={o.monthAmount} currency={currency} />
                </span>
                <span className="text-muted-foreground/70">
                  {tr("spending:budgetEditor.vs")}{" "}
                  <PrivacyAmount value={o.defaultAmount} currency={currency} />
                </span>
                <span
                  className={cn(
                    "ms-auto font-medium",
                    delta === 0
                      ? "text-muted-foreground"
                      : positive
                        ? "text-destructive"
                        : "text-success",
                  )}
                >
                  {delta === 0 ? (
                    "—"
                  ) : (
                    <>
                      {positive ? "+" : ""}
                      <PrivacyAmount value={delta} currency={currency} />
                    </>
                  )}
                </span>
              </div>
            </div>
          );
        })}
      </div>
    </section>
  );
}

function CopyFromMonthRow({
  currentPeriodKey,
  onCopy,
  pending,
}: {
  currentPeriodKey: string;
  onCopy: (sourcePeriodKey: string, overwrite: boolean) => void;
  pending: boolean;
}) {
  const previousMonth = useMemo(() => {
    const [year, month] = currentPeriodKey.split("-").map(Number);
    if (!Number.isFinite(year) || !Number.isFinite(month)) return currentPeriodKey;
    const date = new Date(year, (month ?? 1) - 2, 1);
    return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}`;
  }, [currentPeriodKey]);
  const { t } = useTranslation();
  const [sourceMonth, setSourceMonth] = useState(previousMonth);
  const [overwrite, setOverwrite] = useState(false);

  return (
    <section className={cn(cardSurfaceClassName, "p-3 sm:p-4")}>
      <PanelHeader
        title={t("spending:budgetEditor.copyPlanTitle")}
        icon={<Icons.Copy className="h-3.5 w-3.5" />}
      />
      <p className="text-muted-foreground text-2xs mt-1">
        {t("spending:budgetEditor.copyPlanDesc")}{" "}
        {overwrite
          ? t("spending:budgetEditor.copyOverwrite")
          : t("spending:budgetEditor.copyPreserve")}
      </p>
      <div className="mt-3 flex flex-wrap items-center gap-2">
        <div className="bg-background border-input flex items-center rounded-md border px-2">
          <Icons.Calendar className="text-muted-foreground h-3.5 w-3.5" />
          <input
            type="month"
            value={sourceMonth}
            max={currentPeriodKey}
            aria-label={t("spending:budgetEditor.sourceMonth")}
            onChange={(event) => setSourceMonth(event.target.value || previousMonth)}
            className="text-foreground h-7 w-30 bg-transparent px-2 text-xs outline-none"
          />
        </div>
        <label className="text-muted-foreground text-2xs inline-flex items-center gap-1.5">
          <input
            type="checkbox"
            checked={overwrite}
            onChange={(event) => setOverwrite(event.target.checked)}
            className="accent-foreground h-3 w-3"
          />
          {t("spending:budgetEditor.replaceExisting")}
        </label>
        <Button
          size="sm"
          variant="outline"
          disabled={!sourceMonth || sourceMonth === currentPeriodKey || pending}
          onClick={() => onCopy(sourceMonth, overwrite)}
          className="ms-auto h-7 px-3 text-xs"
        >
          {pending ? t("spending:budgetEditor.copying") : t("spending:budgetEditor.copyPlan")}
        </Button>
      </div>
    </section>
  );
}

function BudgetTotalsPanel({
  totals,
  currency,
}: {
  totals: BudgetSnapshot["computed"]["totals"];
  currency: string;
}) {
  const { t } = useTranslation();
  return (
    <section className={cn(cardSurfaceClassName, "p-3 sm:p-4")}>
      <PanelHeader
        title={t("spending:budgetEditor.totals")}
        icon={<Icons.PieChart className="h-3.5 w-3.5" />}
      />
      <div className="mt-2 grid grid-cols-2 gap-x-4 gap-y-1.5 sm:grid-cols-3">
        <TotalLine
          label={t("spending:budgetEditor.planned")}
          value={totals.spendingPlanned}
          currency={currency}
        />
        <TotalLine
          label={t("spending:budgetEditor.actual")}
          value={totals.spendingActual}
          currency={currency}
        />
        <TotalLine
          label={t("spending:budgetEditor.remaining")}
          value={totals.spendingRemaining}
          currency={currency}
          destructive={totals.spendingRemaining < 0}
        />
        <TotalLine
          label={t("spending:budgetEditor.savingsGoal")}
          value={totals.savingsPlanned}
          currency={currency}
        />
        <TotalLine
          label={t("spending:budgetEditor.saved")}
          value={totals.savingsActual}
          currency={currency}
        />
        <TotalLine
          label={t("spending:cashFlow.income")}
          value={totals.incomePlanned}
          currency={currency}
        />
        <TotalLine
          label={t("spending:budgetEditor.unassigned")}
          value={totals.groupBuffer}
          currency={currency}
        />
        <TotalLine
          label={t("spending:budgetEditor.rolloverIn")}
          value={totals.rolloverIn}
          currency={currency}
        />
      </div>
    </section>
  );
}

function TotalLine({
  label,
  value,
  currency,
  destructive = false,
}: {
  label: string;
  value: number;
  currency: string;
  destructive?: boolean;
}) {
  return (
    <div className="flex min-w-0 flex-col">
      <span className="text-muted-foreground text-2xs tracking-wide uppercase">{label}</span>
      <span
        className={cn(
          "truncate text-sm font-semibold tabular-nums",
          destructive ? "text-destructive" : "text-foreground",
        )}
      >
        <PrivacyAmount value={value} currency={currency} />
      </span>
    </div>
  );
}

function PanelHeader({ title, icon }: { title: string; icon: ReactNode }) {
  return (
    <div className="flex items-center gap-1.5">
      <span className="text-muted-foreground">{icon}</span>
      <h2 className="text-muted-foreground text-2xs font-semibold tracking-[0.08em] uppercase">
        {title}
      </h2>
    </div>
  );
}

function BudgetErrorState({ error, onRetry }: { error: unknown; onRetry: () => void }) {
  const { t } = useTranslation();
  const message = error instanceof Error ? error.message : String(error);
  const missingTables = message.includes("no such table: budget_groups");

  return (
    <section className={cn(cardSurfaceClassName, "p-5")}>
      <div className="flex gap-3">
        <Icons.AlertCircle className="text-destructive mt-0.5 h-5 w-5 shrink-0" />
        <div className="min-w-0 space-y-3">
          <div>
            <h2 className="font-semibold">{t("spending:budgetEditor.dataUnavailable")}</h2>
            <p className="text-muted-foreground mt-1 text-sm">
              {missingTables ? t("spending:budgetEditor.migrationNeeded") : message}
            </p>
          </div>
          <Button size="sm" variant="outline" onClick={onRetry}>
            <Icons.Refresh className="me-2 h-4 w-4" />
            {t("common:retry")}
          </Button>
        </div>
      </div>
    </section>
  );
}

function BudgetSkeleton() {
  return (
    <div className="space-y-4">
      <Skeleton className="h-40 rounded-(--card-radius)" />
      <div className="grid gap-4 xl:grid-cols-[minmax(0,1fr)_22.5rem]">
        <div className="space-y-4">
          <Skeleton className="h-72 rounded-(--card-radius)" />
          <Skeleton className="h-56 rounded-(--card-radius)" />
        </div>
        <div className="space-y-4">
          <Skeleton className="h-52 rounded-(--card-radius)" />
          <Skeleton className="h-64 rounded-(--card-radius)" />
        </div>
      </div>
    </div>
  );
}

function EmptyPanelLine({ children }: { children: ReactNode }) {
  return (
    <div className="text-muted-foreground border-border/40 rounded-lg border border-dashed p-3 text-xs">
      {children}
    </div>
  );
}

function findCategoryTarget(
  targets: BudgetTarget[],
  periodKey: string,
  taxonomyId: string,
  categoryId: string,
) {
  return targets.find(
    (target) =>
      target.targetType === "category" &&
      target.periodKey === periodKey &&
      target.taxonomyId === taxonomyId &&
      target.categoryId === categoryId,
  );
}

function findGroupBufferTarget(targets: BudgetTarget[], periodKey: string, groupId: string) {
  return targets.find(
    (target) =>
      target.targetType === "group_buffer" &&
      target.periodKey === periodKey &&
      target.groupId === groupId,
  );
}

function findGroupRollover(settings: BudgetRolloverSetting[], groupId: string) {
  return settings.find((setting) => setting.targetType === "group" && setting.groupId === groupId);
}

function findCategoryRollover(settings: BudgetRolloverSetting[], row: BudgetCategoryRow) {
  return settings.find(
    (setting) =>
      setting.targetType === "category" &&
      setting.taxonomyId === row.taxonomyId &&
      setting.categoryId === row.categoryId,
  );
}

function safePercent(value: number, total: number) {
  if (total <= 0) return 0;
  return value / total;
}
