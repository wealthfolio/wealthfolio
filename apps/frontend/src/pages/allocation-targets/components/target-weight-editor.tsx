import type { NumberFormatting } from "@wealthfolio/ui";
import { getCategoryLabel } from "@/lib/taxonomy-labels";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { cn } from "@/lib/utils";
import { Icons, useNumericDraft, useNumberFormatting } from "@wealthfolio/ui";
import type { BandType, TaxonomyCategory } from "@/lib/types";
import {
  allocationTargetColorForRow,
  type AllocationTargetColorMap,
} from "./allocation-target-colors";

export interface WeightDraft {
  categoryId: string;
  targetBps: number; // 0–10000
  isLocked: boolean;
  isUserSet?: boolean; // user explicitly set this value — don't auto-redistribute it
}

interface TargetWeightEditorProps {
  categories: TaxonomyCategory[];
  weights: WeightDraft[];
  currentAllocation?: Record<string, number>; // categoryId → pct 0-100
  colorByCategory: AllocationTargetColorMap;
  categoryLabel?: string;
  bandType: BandType;
  driftBandBps: number;
  relativeFactorBps: number;
  onChange: (weights: WeightDraft[]) => void;
}

function isFixed(weight: WeightDraft, changedId: string): boolean {
  return weight.categoryId === changedId || weight.isLocked || !!weight.isUserSet;
}

function redistribute(weights: WeightDraft[], changedId: string, newBps: number): WeightDraft[] {
  const bps = Math.max(0, Math.min(10000, newBps));
  const updated = weights.map((n) =>
    n.categoryId === changedId ? { ...n, targetBps: bps, isUserSet: true } : n,
  );

  const fixedTotal = updated.reduce((s, n) => (isFixed(n, changedId) ? s + n.targetBps : s), 0);
  const remaining = 10000 - fixedTotal;
  const flexible = updated.filter((n) => !isFixed(n, changedId));

  if (flexible.length === 0) return updated;
  if (remaining <= 0) {
    return updated.map((n) => (!isFixed(n, changedId) ? { ...n, targetBps: 0 } : n));
  }

  const flexTotal = flexible.reduce((s, n) => s + n.targetBps, 0);

  if (flexTotal === 0) {
    const perCat = Math.floor(remaining / flexible.length);
    let leftover = remaining - perCat * flexible.length;
    return updated.map((n) => {
      if (isFixed(n, changedId)) return n;
      const extra = leftover-- > 0 ? 1 : 0;
      return { ...n, targetBps: perCat + extra };
    });
  }

  // Proportional redistribution among flexible (non-fixed) weights.
  let distributed = 0;
  const result = updated.map((n) => {
    if (isFixed(n, changedId)) return n;
    const share = Math.round((n.targetBps / flexTotal) * remaining);
    distributed += share;
    return { ...n, targetBps: share };
  });
  // Fix rounding error on largest flexible weight.
  const diff = remaining - distributed;
  if (diff !== 0) {
    let largestIdx = -1;
    let largestBps = -1;
    result.forEach((n, i) => {
      if (!isFixed(n, changedId) && n.targetBps > largestBps) {
        largestBps = n.targetBps;
        largestIdx = i;
      }
    });
    if (largestIdx >= 0)
      result[largestIdx] = {
        ...result[largestIdx],
        targetBps: result[largestIdx].targetBps + diff,
      };
  }
  return result;
}

function effectiveBandPct(
  targetBps: number,
  bandType: BandType,
  driftBandBps: number,
  relativeFactorBps: number,
): number {
  if (bandType === "absolute") return driftBandBps / 100;
  const relative = (targetBps * relativeFactorBps) / 10_000 / 100;
  return Math.max(relative, driftBandBps / 100);
}

function driftTone(
  drift: number,
  bandPct: number,
  t: TFunction,
  numbers: NumberFormatting,
): { label: string; className: string } {
  if (Math.abs(drift) <= bandPct) {
    return {
      label: t("allocation:editor.onTarget"),
      className: "bg-muted text-muted-foreground",
    };
  }
  if (drift > 0) {
    return {
      label: t("allocation:editor.over", {
        value: numbers.formatPercent(drift / 100, { digits: 1 }),
      }),
      className: "bg-allocation-over/15 text-allocation-over",
    };
  }
  return {
    label: t("allocation:editor.under", {
      value: numbers.formatPercent(drift / 100, { digits: 1 }),
    }),
    className: "bg-allocation-under/15 text-allocation-under",
  };
}

export function TargetWeightEditor({
  categories,
  weights: givenWeights,
  currentAllocation = {},
  colorByCategory,
  categoryLabel,
  bandType,
  driftBandBps,
  relativeFactorBps,
  onChange,
}: TargetWeightEditorProps) {
  const { t } = useTranslation();
  const numbers = useNumberFormatting();
  const resolvedCategoryLabel = categoryLabel ?? t("allocation:editor.assetClass");
  // A category added after the target was saved has no weight yet; a zero one
  // lets it be edited like the rest.
  const weights = useMemo(() => {
    const weighted = new Set(givenWeights.map((weight) => weight.categoryId));
    const missing = categories.filter((category) => !weighted.has(category.id));
    if (missing.length === 0) return givenWeights;
    return [
      ...givenWeights,
      ...missing.map((category) => ({ categoryId: category.id, targetBps: 0, isLocked: false })),
    ];
  }, [givenWeights, categories]);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [liveBps, setLiveBps] = useState<number | null>(null);
  const editingWeight = weights.find((weight) => weight.categoryId === editingId);
  const weightDraft = useNumericDraft((editingWeight?.targetBps ?? 0) / 100, {
    acceptPercent: true,
    minimumFractionDigits: 1,
    maximumFractionDigits: 1,
  });

  // Preview weights: redistribute live while user is typing, so other rows update in real-time.
  const previewWeights =
    editingId !== null && liveBps !== null ? redistribute(weights, editingId, liveBps) : weights;

  const totalBps = previewWeights.reduce((s, n) => s + n.targetBps, 0);
  const isValid = totalBps === 10000;

  function getWeightBps(categoryId: string): number {
    return previewWeights.find((n) => n.categoryId === categoryId)?.targetBps ?? 0;
  }
  function getIsLocked(categoryId: string): boolean {
    return weights.find((n) => n.categoryId === categoryId)?.isLocked ?? false;
  }

  function startEdit(categoryId: string) {
    if (getIsLocked(categoryId)) return;
    setEditingId(categoryId);
    setLiveBps(null);
    weightDraft.reset();
  }

  function commitEdit(categoryId: string) {
    const result = weightDraft.commit();
    const pct =
      result.status === "empty" ? 0 : result.status === "valid" ? result.value : undefined;
    if (pct !== undefined) {
      const bps = Math.round(Math.min(100, Math.max(0, pct)) * 100);
      onChange(redistribute(weights, categoryId, bps));
    }
    setEditingId(null);
    setLiveBps(null);
  }

  function toggleLock(categoryId: string) {
    onChange(
      weights.map((n) => (n.categoryId === categoryId ? { ...n, isLocked: !n.isLocked } : n)),
    );
  }

  const rows = categories.map((cat, index) => {
    const bps = getWeightBps(cat.id);
    const currentPct = currentAllocation[cat.id] ?? 0;
    const targetPct = bps / 100;
    const drift = currentPct - targetPct;
    const bandPct = effectiveBandPct(bps, bandType, driftBandBps, relativeFactorBps);
    return {
      cat,
      bps,
      currentPct,
      targetPct,
      drift,
      bandPct,
      color: allocationTargetColorForRow({ categoryId: cat.id }, colorByCategory, index),
      isLocked: getIsLocked(cat.id),
      isEditing: editingId === cat.id,
    };
  });

  const biggestMove = [...rows]
    .filter((row) => Math.abs(row.drift) > row.bandPct)
    .sort((a, b) => Math.abs(b.drift) - Math.abs(a.drift))[0];

  return (
    <div className="space-y-1 overflow-x-auto">
      <div className="min-w-[58rem]">
        {/* Column headers */}
        <div className="text-muted-foreground text-2xs grid grid-cols-[minmax(8rem,1fr)_minmax(12rem,2fr)_4.25rem_5rem_6rem_1.75rem] gap-4 border-b px-1 pb-2 font-medium tracking-wider uppercase">
          <span>{resolvedCategoryLabel}</span>
          <span>{t("allocation:editor.todayVsTarget")}</span>
          <span className="text-end">{t("allocation:editor.current")}</span>
          <span className="text-end">{t("allocation:editor.target")}</span>
          <span className="text-end">{t("allocation:editor.drift")}</span>
          <span />
        </div>

        {/* Category rows */}
        <div className="max-w-none! divide-y">
          {rows.map((row) => {
            const tone = driftTone(row.drift, row.bandPct, t, numbers);
            return (
              <div
                key={row.cat.id}
                className="hover:bg-muted/30 group grid grid-cols-[minmax(8rem,1fr)_minmax(12rem,2fr)_4.25rem_5rem_6rem_1.75rem] items-center gap-4 rounded px-1 py-3"
              >
                {/* Name */}
                <div className="flex items-center gap-2">
                  <span
                    className="h-2 w-2 shrink-0 rounded-full"
                    style={{ background: row.color }}
                  />
                  <span className="text-foreground truncate text-sm font-medium">
                    {getCategoryLabel(t, row.cat.taxonomyId, row.cat.id, row.cat.name)}
                  </span>
                </div>

                {/* Today vs target */}
                <div className="bg-muted/60 relative h-2 rounded-full">
                  <div
                    className="h-full rounded-full"
                    style={{
                      width: `${Math.min(100, Math.max(0, row.currentPct))}%`,
                      background: row.color,
                      opacity: 0.58,
                    }}
                  />
                  <span
                    className="bg-foreground absolute top-1/2 h-5 w-px -translate-y-1/2 rounded-full"
                    style={{
                      insetInlineStart: `calc(${Math.min(100, Math.max(0, row.targetPct))}% - 1px)`,
                    }}
                  />
                </div>

                {/* Current % */}
                <span className="text-muted-foreground text-end text-xs tabular-nums">
                  {row.currentPct > 0
                    ? numbers.formatPercent(row.currentPct / 100, { digits: 1 })
                    : "—"}
                </span>

                {/* Target input */}
                <div className="flex items-center justify-end gap-0.5">
                  {row.isEditing ? (
                    <input
                      type="text"
                      inputMode="decimal"
                      aria-label={`${getCategoryLabel(t, row.cat.taxonomyId, row.cat.id, row.cat.name)} ${t("allocation:vsTarget.target")}`}
                      min={0}
                      max={100}
                      step={1}
                      {...weightDraft.inputProps}
                      autoFocus
                      onChange={(event) => {
                        const result = weightDraft.setText(event.currentTarget.value);
                        if (result.status === "valid")
                          setLiveBps(Math.round(Math.min(100, Math.max(0, result.value)) * 100));
                      }}
                      onBlur={() => commitEdit(row.cat.id)}
                      className="border-primary bg-background focus:ring-primary w-12 [appearance:textfield] rounded border px-1.5 py-1 text-end text-sm tabular-nums focus:ring-1 focus:outline-none [&::-webkit-inner-spin-button]:appearance-none [&::-webkit-outer-spin-button]:appearance-none"
                    />
                  ) : (
                    <button
                      type="button"
                      onClick={() => startEdit(row.cat.id)}
                      disabled={row.isLocked}
                      title={
                        row.isLocked
                          ? t("allocation:editor.locked")
                          : t("allocation:editor.editTarget")
                      }
                      className={cn(
                        "bg-background/45 inline-flex h-7 w-14 items-center justify-end rounded-md border px-2 text-end text-sm tabular-nums transition-colors",
                        row.isLocked
                          ? "border-border/40 text-muted-foreground cursor-not-allowed opacity-60"
                          : "border-border/70 text-foreground hover:border-foreground/45 hover:bg-muted/40 cursor-text",
                        row.bps > 0 ? "text-foreground font-medium" : "text-muted-foreground",
                      )}
                    >
                      {numbers.formatDecimal(row.targetPct, {
                        minimumFractionDigits: 1,
                        maximumFractionDigits: 1,
                        useGrouping: false,
                      })}
                    </button>
                  )}
                  <span className="text-muted-foreground text-xs">%</span>
                </div>

                {/* Drift */}
                <span
                  className={cn(
                    "text-2xs justify-self-end rounded-md px-2 py-1 font-medium tabular-nums",
                    tone.className,
                  )}
                >
                  {tone.label}
                </span>

                {/* Lock */}
                <button
                  type="button"
                  onClick={() => toggleLock(row.cat.id)}
                  className={cn(
                    "flex h-6 w-6 items-center justify-center rounded transition-colors",
                    row.isLocked
                      ? "text-foreground"
                      : "text-muted-foreground/40 pointer-coarse:text-muted-foreground hover:text-foreground opacity-0 group-hover:opacity-100 pointer-coarse:opacity-100",
                  )}
                  title={row.isLocked ? t("allocation:editor.unlock") : t("allocation:editor.lock")}
                >
                  {row.isLocked ? (
                    <Icons.Lock className="h-3.5 w-3.5" />
                  ) : (
                    <Icons.LockOpen className="h-3.5 w-3.5" />
                  )}
                </button>
              </div>
            );
          })}
        </div>

        {/* Total row */}
        <div className="max-w-none! border-t pt-3">
          <div className="grid grid-cols-[minmax(8rem,1fr)_minmax(12rem,2fr)_4.25rem_5rem_6rem_1.75rem] gap-4 px-1">
            <span className="text-sm font-medium">{t("allocation:editor.total")}</span>
            <span />
            <span />
            <span
              className={cn(
                "text-end text-sm font-semibold tabular-nums",
                isValid ? "text-success-subtle-foreground" : "text-destructive",
              )}
            >
              {numbers.formatPercent(totalBps / 10000, { digits: 1 })}
              {isValid && " ✓"}
            </span>
            <span />
            <span />
          </div>
          {!isValid && (
            <p className="text-destructive text-2xs mt-0.5 px-1">
              {totalBps < 10000
                ? t("allocation:editor.unallocated", {
                    value: numbers.formatPercent((10000 - totalBps) / 10000, { digits: 1 }),
                  })
                : t("allocation:editor.over100", {
                    value: numbers.formatPercent((totalBps - 10000) / 10000, { digits: 1 }),
                  })}
            </p>
          )}
        </div>
        {biggestMove && (
          <p className="text-muted-foreground border-t px-1 pt-3 text-xs">
            {t("allocation:editor.largestGapPrefix")}{" "}
            <span className="text-foreground font-medium">
              {biggestMove.drift > 0
                ? t("allocation:editor.largestGapAbove", {
                    category: getCategoryLabel(
                      t,
                      biggestMove.cat.taxonomyId,
                      biggestMove.cat.id,
                      biggestMove.cat.name,
                    ),
                    value: numbers.formatPercent(Math.abs(biggestMove.drift) / 100, { digits: 1 }),
                  })
                : t("allocation:editor.largestGapBelow", {
                    category: getCategoryLabel(
                      t,
                      biggestMove.cat.taxonomyId,
                      biggestMove.cat.id,
                      biggestMove.cat.name,
                    ),
                    value: numbers.formatPercent(Math.abs(biggestMove.drift) / 100, { digits: 1 }),
                  })}
            </span>
            .
          </p>
        )}
      </div>
    </div>
  );
}
