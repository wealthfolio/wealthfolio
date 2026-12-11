import { activityTexts } from "@/lib/activity-utils";
import { getCategoryPathLabel } from "@/lib/taxonomy-labels";
import { updateToolResult } from "@/adapters";
import { QuickCategorizePopover } from "@/features/spending/components/quick-categorize-popover";
import { useBulkAssignCategories } from "@/features/spending/hooks/use-cash-activities";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { useSettingsContext } from "@/lib/settings-provider";
import { cn } from "@/lib/utils";
import type { ToolCallMessagePartProps } from "@assistant-ui/react";
import { makeAssistantToolUI } from "@assistant-ui/react";
import {
  Alert,
  AlertDescription,
  AlertTitle,
  Badge,
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  Checkbox,
  useAmountFormatting,
  useDateFormatting,
  Spinner,
  useNumberFormatting,
} from "@wealthfolio/ui";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { memo, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { useRuntimeContext } from "../../hooks/use-runtime-context";
import type {
  ProposeCategoriesArgs,
  ProposeCategoriesOutput,
  ProposeCategoryOption,
  ProposeCategoryProposal,
} from "../../types";
import { categoryPickerScope, unwrapSpendingResult } from "./spending-result-utils";
import { createActivityAmountFormatter, formatActivityAmount, formatActivityDate } from "./shared";

type CategorizationProposalsToolUIContentProps = Omit<
  ToolCallMessagePartProps<ProposeCategoriesArgs, ProposeCategoriesOutput>,
  "result"
> & { result?: unknown };

interface RowDraft {
  activityId: string;
  activityDate: string;
  amount: number;
  currency: string;
  notes: string | null;
  description?: string | null;
  taxonomyId: string;
  categoryId: string;
  categoryPath: string;
  categoryColor: string;
  confidence: number;
  source: string;
  explanation: string;
  selected: boolean;
}

/** The statement's text, then the user's note when it differs. */
function ActivityTextCell({
  description,
  notes,
  emptyLabel,
}: {
  description?: string | null;
  notes: string | null;
  emptyLabel: string;
}) {
  const texts = activityTexts(description, notes);
  const shown = texts.description ?? texts.note;
  return (
    <span
      dir="auto"
      className="flex-1 truncate"
      title={[texts.description, texts.note].filter(Boolean).join(" · ")}
    >
      {shown ?? <span className="text-muted-foreground italic">{emptyLabel}</span>}
      {texts.description && texts.note && (
        <span className="text-muted-foreground"> · {texts.note}</span>
      )}
    </span>
  );
}

function confidenceVariant(confidence: number) {
  if (confidence >= 0.85) return "success-subtle";
  if (confidence >= 0.6) return "warning-subtle";
  return "outline";
}

function ProposalsLoadingState() {
  const { t } = useTranslation();
  return (
    <Card className="bg-muted/40 border-primary/10 w-full overflow-hidden">
      <CardContent className="flex items-center gap-3 py-5">
        <div className="bg-primary/10 flex h-9 w-9 shrink-0 items-center justify-center rounded-full">
          <Icons.Sparkles className="text-primary h-4 w-4 animate-pulse" />
        </div>
        <div className="min-w-0 flex-1">
          <p className="text-sm font-medium">{t("ai:categorization.categorizing")}</p>
          <p className="text-muted-foreground mt-0.5 text-xs">
            {t("ai:categorization.categorizingHint")}
          </p>
        </div>
        <Spinner className="text-muted-foreground h-4 w-4 shrink-0" />
      </CardContent>
    </Card>
  );
}

export function CategorizationProposalsContentImpl({
  result: rawResult,
  status,
  toolCallId,
}: CategorizationProposalsToolUIContentProps) {
  const result = useMemo(
    () => unwrapSpendingResult<ProposeCategoriesOutput>(rawResult),
    [rawResult],
  );
  const amountFormatting = useAmountFormatting();
  const dateFormatting = useDateFormatting();

  const { t } = useTranslation();
  const numbers = useNumberFormatting();
  const { settings } = useSettingsContext();
  const baseCurrency = settings?.baseCurrency ?? "USD";
  const { isBalanceHidden } = useBalancePrivacy();
  const runtime = useRuntimeContext();
  const threadId = runtime.currentThreadId;
  const amountFormatter = useMemo(
    () => createActivityAmountFormatter(amountFormatting),
    [amountFormatting],
  );
  const bulkAssign = useBulkAssignCategories();

  const isLoading = status?.type === "running";
  const isIncomplete = status?.type === "incomplete";

  const categoryColorMap = useMemo(() => {
    const map = new Map<string, string>();
    for (const tax of result?.taxonomies ?? []) {
      for (const cat of tax.categories) {
        map.set(cat.categoryId, cat.color);
      }
    }
    return map;
  }, [result?.taxonomies]);

  const categoryPathMap = useMemo(() => {
    const map = new Map<string, ProposeCategoryOption & { taxonomyId: string }>();
    for (const tax of result?.taxonomies ?? []) {
      for (const cat of tax.categories) {
        map.set(cat.categoryId, { ...cat, taxonomyId: tax.taxonomyId });
      }
    }
    return map;
  }, [result?.taxonomies]);

  const initialRows = useMemo<RowDraft[]>(() => {
    if (!result) return [];
    return (result.proposals ?? []).map((p: ProposeCategoryProposal) => ({
      activityId: p.activityId,
      activityDate: p.activityDate,
      amount: p.amount,
      currency: p.currency,
      notes: p.notes,
      description: p.description,
      taxonomyId: p.taxonomyId,
      categoryId: p.categoryId,
      categoryPath: p.categoryPath,
      categoryColor: categoryColorMap.get(p.categoryId) ?? "#94a3b8",
      confidence: p.confidence,
      source: p.source,
      explanation: p.explanation,
      selected: p.confidence >= 0.6,
    }));
  }, [result, categoryColorMap]);

  const [rows, setRows] = useState<RowDraft[]>(initialRows);
  const [pickedUnproposedIds, setPickedUnproposedIds] = useState<Set<string>>(new Set());
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [localSubmitted, setLocalSubmitted] = useState(false);
  const [localAppliedCount, setLocalAppliedCount] = useState<number | null>(null);

  useEffect(() => {
    setRows(initialRows);
    setPickedUnproposedIds(new Set());
  }, [initialRows]);

  const visibleUnproposed = useMemo(
    () => (result?.unproposed ?? []).filter((row) => !pickedUnproposedIds.has(row.activityId)),
    [result?.unproposed, pickedUnproposedIds],
  );

  const isSubmitted = localSubmitted || result?.submitted === true;
  const selectedCount = rows.filter((r) => r.selected).length;
  const isSubmitting = bulkAssign.isPending;
  const canSubmit = !isSubmitted && !isSubmitting && selectedCount > 0;
  const appliedCount = localAppliedCount ?? result?.appliedCount ?? 0;

  if (isLoading) return <ProposalsLoadingState />;

  if (isIncomplete) {
    return (
      <Alert variant="destructive">
        <Icons.AlertCircle />
        <AlertTitle>{t("ai:categorization.failedLoad")}</AlertTitle>
      </Alert>
    );
  }

  if (!result) {
    return (
      <Alert variant="destructive">
        <Icons.AlertCircle />
        <AlertTitle>{t("ai:categorization.noProposals")}</AlertTitle>
      </Alert>
    );
  }

  const summary = result.summary ?? {
    total: (result.proposals?.length ?? 0) + (result.unproposed?.length ?? 0),
    proposed: result.proposals?.length ?? 0,
    unproposed: result.unproposed?.length ?? 0,
    avgConfidence:
      (result.proposals?.length ?? 0) > 0
        ? result.proposals.reduce((acc, p) => acc + (p.confidence ?? 0), 0) /
          result.proposals.length
        : 0,
  };

  const toggleRow = (activityId: string) => {
    setRows((prev) =>
      prev.map((r) => (r.activityId === activityId ? { ...r, selected: !r.selected } : r)),
    );
  };

  const updateRowCategory = (activityId: string, taxonomyId: string, categoryId: string) => {
    if (rows.find((row) => row.activityId === activityId)?.taxonomyId !== taxonomyId) return;
    const cat = categoryPathMap.get(categoryId);
    setRows((prev) =>
      prev.map((r) =>
        r.activityId === activityId
          ? {
              ...r,
              taxonomyId,
              categoryId,
              categoryPath: cat?.path ?? r.categoryPath,
              categoryColor: cat?.color ?? r.categoryColor,
              source: "manual",
              explanation: t("ai:categorization.editedByUser"),
              confidence: 1,
              selected: true,
            }
          : r,
      ),
    );
  };

  const handleAcceptAll = () => setRows((prev) => prev.map((r) => ({ ...r, selected: true })));
  const handleAcceptHighConfidence = () =>
    setRows((prev) => prev.map((r) => ({ ...r, selected: r.confidence >= 0.85 })));
  const handleRejectAll = () => setRows((prev) => prev.map((r) => ({ ...r, selected: false })));

  const handleSubmit = async () => {
    if (!canSubmit) return;
    setSubmitError(null);

    const accepted = rows.filter((r) => r.selected);
    try {
      const applied = await bulkAssign.mutateAsync(
        accepted.map((r) => ({
          activityId: r.activityId,
          taxonomyId: r.taxonomyId,
          categoryId: r.categoryId,
        })),
      );

      setLocalSubmitted(true);
      setLocalAppliedCount(applied.length);

      if (threadId && toolCallId) {
        try {
          await updateToolResult({
            threadId,
            toolCallId,
            resultPatch: {
              submitted: true,
              draftStatus: "applied",
              appliedCount: applied.length,
              submittedAt: new Date().toISOString(),
            },
          });
        } catch (error) {
          console.error("Failed to persist categorization tool state:", error);
        }
      }
    } catch (error) {
      setSubmitError(error instanceof Error ? error.message : t("ai:categorization.failedApply"));
    }
  };

  return (
    <Card className="bg-muted/40 border-primary/10 w-full overflow-hidden">
      <CardHeader className="pb-2">
        <div className="flex flex-wrap items-start justify-between gap-2">
          <div>
            <CardTitle className="text-sm font-medium">{t("ai:categorization.title")}</CardTitle>
            <p className="text-muted-foreground mt-1 text-xs">
              {t("ai:categorization.summary", {
                proposed: summary.proposed,
                unproposed: summary.unproposed,
                confidence: Math.round((summary.avgConfidence ?? 0) * 100),
              })}
            </p>
          </div>
          <Badge variant="outline" className="text-xs">
            {t("ai:categorization.selected", { count: selectedCount })}
          </Badge>
        </div>
      </CardHeader>
      <CardContent className="space-y-3 px-0 pb-3">
        {!isSubmitted && rows.length > 0 && (
          <div className="flex flex-wrap items-center justify-between gap-2 px-6">
            <label className="flex cursor-pointer items-center gap-2 text-xs">
              <Checkbox
                checked={rows.length > 0 && selectedCount === rows.length}
                indeterminate={selectedCount > 0 && selectedCount < rows.length}
                onCheckedChange={(checked) =>
                  checked === true ? handleAcceptAll() : handleRejectAll()
                }
                aria-label={t("ai:categorization.selectAllRows")}
              />
              <span className="text-muted-foreground">
                {t("ai:categorization.selectAll", {
                  selected: selectedCount,
                  total: rows.length,
                })}
              </span>
            </label>
            <Button
              size="sm"
              variant="outline"
              onClick={handleAcceptHighConfidence}
              disabled={isSubmitting}
            >
              {t("ai:categorization.selectHighConfidence")}
            </Button>
          </div>
        )}

        <div className="max-h-105 overflow-y-auto px-2">
          {rows.length === 0 && visibleUnproposed.length === 0 && (
            <p className="text-muted-foreground px-4 py-6 text-center text-xs">
              {(result.taxonomies?.length ?? 0) === 0
                ? t("ai:categorization.noTaxonomies")
                : t("ai:categorization.noTransactions")}
            </p>
          )}

          {rows.map((row) => (
            <div
              key={row.activityId}
              className={cn(
                "hover:bg-background/50 flex items-center gap-3 rounded-md px-4 py-2 text-xs",
                row.selected && "bg-background/40",
              )}
            >
              <Checkbox
                checked={row.selected}
                onCheckedChange={() => toggleRow(row.activityId)}
                disabled={isSubmitted}
                aria-label={t("ai:categorization.selectRow")}
              />
              <span className="text-muted-foreground w-24 whitespace-nowrap tabular-nums">
                {formatActivityDate(row.activityDate, dateFormatting)}
              </span>
              <span className="w-24 text-end tabular-nums">
                {formatActivityAmount(
                  row.amount,
                  amountFormatter,
                  isBalanceHidden,
                  row.currency || baseCurrency,
                )}
              </span>
              <ActivityTextCell
                description={row.description}
                notes={row.notes}
                emptyLabel={t("ai:categorization.noNotes")}
              />
              <QuickCategorizePopover
                trigger={
                  <button
                    type="button"
                    className="hover:bg-muted/70 text-2xs inline-flex items-center gap-1.5 rounded-full border px-2 py-0.5"
                    disabled={isSubmitted}
                  >
                    <span
                      className="h-2 w-2 rounded-full"
                      style={{ backgroundColor: row.categoryColor }}
                    />
                    <span className="max-w-45 truncate">
                      {getCategoryPathLabel(
                        t,
                        row.taxonomyId,
                        row.categoryId,
                        row.categoryPath,
                        result.taxonomies?.find(
                          (taxonomy) => taxonomy.taxonomyId === row.taxonomyId,
                        )?.categories ?? [],
                      )}
                    </span>
                  </button>
                }
                selectedCategoryId={row.categoryId}
                scope={categoryPickerScope(row.taxonomyId) ?? "expense"}
                onSelect={(taxonomyId, categoryId) =>
                  updateRowCategory(row.activityId, taxonomyId, categoryId)
                }
              />
              <Badge
                variant={confidenceVariant(row.confidence)}
                className={cn(
                  "text-2xs uppercase",
                  confidenceVariant(row.confidence) === "outline" &&
                    "bg-muted text-muted-foreground border-border",
                )}
                title={row.explanation}
              >
                {numbers.formatPercent(row.confidence, { digits: 0 })}
              </Badge>
            </div>
          ))}

          {visibleUnproposed.length > 0 && (
            <div className="mt-3 border-t pt-2">
              <p className="text-muted-foreground text-2xs px-4 pb-1 tracking-wide uppercase">
                {t("ai:categorization.needsManualChoice", { count: visibleUnproposed.length })}
              </p>
              {visibleUnproposed.map((row) => (
                <div
                  key={row.activityId}
                  className="hover:bg-background/40 flex items-center gap-3 rounded-md px-4 py-2 text-xs"
                >
                  <span className="w-5" />
                  <span className="text-muted-foreground w-24 whitespace-nowrap tabular-nums">
                    {formatActivityDate(row.activityDate, dateFormatting)}
                  </span>
                  <span className="w-24 text-end tabular-nums">
                    {formatActivityAmount(
                      row.amount,
                      amountFormatter,
                      isBalanceHidden,
                      row.currency || baseCurrency,
                    )}
                  </span>
                  <ActivityTextCell
                    description={row.description}
                    notes={row.notes}
                    emptyLabel={t("ai:categorization.noNotes")}
                  />
                  <QuickCategorizePopover
                    trigger={
                      <button
                        type="button"
                        className="text-muted-foreground hover:bg-muted/70 text-2xs inline-flex items-center gap-1 rounded-full border border-dashed px-2 py-0.5"
                        disabled={!categoryPickerScope(row.allowedTaxonomyId)}
                      >
                        <Icons.Plus className="h-3 w-3" />
                        {t("ai:categorization.pickCategory")}
                      </button>
                    }
                    scope={categoryPickerScope(row.allowedTaxonomyId) ?? "expense"}
                    onSelect={(taxonomyId, categoryId) => {
                      if (taxonomyId !== row.allowedTaxonomyId) return;
                      const cat = categoryPathMap.get(categoryId);
                      setPickedUnproposedIds((prev) => {
                        const next = new Set(prev);
                        next.add(row.activityId);
                        return next;
                      });
                      setRows((prev) => [
                        ...prev,
                        {
                          activityId: row.activityId,
                          activityDate: row.activityDate,
                          amount: row.amount,
                          currency: row.currency,
                          notes: row.notes,
                          description: row.description,
                          taxonomyId,
                          categoryId,
                          categoryPath: cat?.path ?? "",
                          categoryColor: cat?.color ?? "#94a3b8",
                          confidence: 1,
                          source: "manual",
                          explanation: t("ai:categorization.pickedManually"),
                          selected: true,
                        },
                      ]);
                    }}
                  />
                </div>
              ))}
            </div>
          )}
        </div>

        {submitError && (
          <div className="mx-6">
            <Alert variant="error">
              <Icons.AlertCircle className="h-4 w-4" />
              <AlertTitle>{t("ai:categorization.failedApplyTitle")}</AlertTitle>
              <AlertDescription className="text-xs break-words">{submitError}</AlertDescription>
            </Alert>
          </div>
        )}

        {isSubmitted && (
          <div className="px-6">
            <Alert variant="success" className="px-3 py-2">
              <Icons.Check />
              <AlertTitle>
                {t("ai:categorization.transactionsCategorized", { count: appliedCount })}
              </AlertTitle>
              <AlertDescription className="text-xs">
                {t("ai:categorization.categoriesSaved")}
              </AlertDescription>
            </Alert>
          </div>
        )}

        {!isSubmitted && rows.length > 0 && (
          <div className="flex items-center justify-end px-6 pt-1">
            <Button onClick={handleSubmit} disabled={!canSubmit}>
              {isSubmitting ? (
                <Spinner className="me-2 h-4 w-4" />
              ) : (
                <Icons.Check className="me-2 h-4 w-4" />
              )}
              {selectedCount > 0
                ? t("ai:categorization.applySelected", { count: selectedCount })
                : t("ai:categorization.apply")}
            </Button>
          </div>
        )}
      </CardContent>
    </Card>
  );
}

const CategorizationProposalsContent = memo(CategorizationProposalsContentImpl);

export const CategorizationProposalsToolUI = makeAssistantToolUI<
  ProposeCategoriesArgs,
  ProposeCategoriesOutput
>({
  toolName: "propose_transaction_categories",
  render: (props) => {
    return <CategorizationProposalsContent {...props} />;
  },
});
