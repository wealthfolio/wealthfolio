import i18n from "i18next";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";

import { QueryKeys } from "@/lib/query-keys";

import {
  createCategorizationRule,
  deleteCategorizationRule,
  importRulePreset,
  listCategorizationRules,
  listRulePresets,
  removeRulePreset,
  rerunCategorizationRulesDetailed,
  updateCategorizationRule,
} from "../adapters/rules";
import { invalidateSpendingCaches } from "../lib/invalidation";
import type {
  CategorizationRule,
  ImportPresetResult,
  NewCategorizationRule,
  RemovePresetResult,
  RulePresetSummary,
  UpdateCategorizationRule,
} from "../types/rule";

export function useCategorizationRules() {
  return useQuery<CategorizationRule[], Error>({
    queryKey: [QueryKeys.SPENDING_RULES],
    queryFn: listCategorizationRules,
  });
}

export function useCategorizationRuleMutations() {
  const qc = useQueryClient();
  const invalidate = () => {
    qc.invalidateQueries({ queryKey: [QueryKeys.SPENDING_RULES] });
  };

  const create = useMutation({
    mutationFn: (rule: NewCategorizationRule) => createCategorizationRule(rule),
    onSuccess: () => {
      invalidate();
      toast.success(i18n.t("ai:createRule.ruleCreated"));
    },
    onError: () => toast.error(i18n.t("common:notifications.failed_to_create_rule")),
  });

  const update = useMutation({
    mutationFn: ({ id, patch }: { id: string; patch: UpdateCategorizationRule }) =>
      updateCategorizationRule(id, patch),
    onSuccess: () => {
      invalidate();
      toast.success(i18n.t("common:notifications.rule_updated"));
    },
    onError: () => toast.error(i18n.t("common:notifications.failed_to_update_rule")),
  });

  const remove = useMutation({
    mutationFn: (id: string) => deleteCategorizationRule(id),
    onSuccess: () => {
      invalidate();
      toast.success(i18n.t("common:notifications.rule_deleted"));
    },
    onError: () => toast.error(i18n.t("common:notifications.failed_to_delete_rule")),
  });

  const rerun = useMutation({
    mutationFn: (onlyUncategorized: boolean) => rerunCategorizationRulesDetailed(onlyUncategorized),
    onSuccess: (summary, onlyUncategorized) => {
      // Rerun touches every cash activity's category — refresh report/budget too.
      invalidateSpendingCaches(qc);
      const details: string[] = [];
      if (summary.payeesChanged > 0) {
        details.push(i18n.t("spending:rules.runPayees", { count: summary.payeesChanged }));
      }
      if (summary.incompatible > 0) {
        details.push(i18n.t("spending:rules.runIncompatible", { count: summary.incompatible }));
      }
      // Uncategorized-only runs skip every categorized row by request, so only a
      // full re-run reports the manual categories and splits it kept.
      const protectedCount = onlyUncategorized
        ? 0
        : summary.protectedManual + summary.protectedSplits;
      if (protectedCount > 0) {
        details.push(i18n.t("spending:rules.runProtected", { count: protectedCount }));
      }
      if (summary.unchanged > 0) {
        details.push(i18n.t("spending:rules.runUnchanged", { count: summary.unchanged }));
      }
      if (summary.withoutTarget > 0) {
        details.push(i18n.t("spending:rules.runWithoutTarget", { count: summary.withoutTarget }));
      }
      const notify = summary.incompatible > 0 ? toast.warning : toast.success;
      notify(
        i18n.t(
          onlyUncategorized
            ? "spending:txTab.categorizedCount"
            : "common:notifications.recategorized",
          { count: summary.changed },
        ),
        { description: details.length > 0 ? details.join(" ") : undefined },
      );
    },
    onError: () => toast.error(i18n.t("common:notifications.failed_to_re_run_rules")),
  });

  return { create, update, remove, rerun };
}

export function useRulePresets() {
  return useQuery<RulePresetSummary[], Error>({
    queryKey: [QueryKeys.SPENDING_RULES, "presets"],
    queryFn: listRulePresets,
  });
}

export function useImportRulePreset() {
  const qc = useQueryClient();
  return useMutation<ImportPresetResult, Error, string>({
    mutationFn: (presetId: string) => importRulePreset(presetId),
    onSuccess: (result) => {
      qc.invalidateQueries({ queryKey: [QueryKeys.SPENDING_RULES] });
      qc.invalidateQueries({ queryKey: [QueryKeys.SPENDING_RULES, "presets"] });
      const skipped = result.skippedExisting + result.skippedUnknownCategory;
      const skippedSuffix = skipped > 0 ? `, ${skipped} skipped` : "";
      const updatedSuffix = result.updated > 0 ? `, ${result.updated} updated` : "";
      toast.success(
        `Imported ${result.added} rule${result.added === 1 ? "" : "s"}${updatedSuffix}${skippedSuffix}.`,
      );
    },
    onError: (error) => {
      const details = error instanceof Error ? error.message : String(error);
      toast.error(details ? `Failed to import preset: ${details}` : "Failed to import preset.");
    },
  });
}

export function useRemoveRulePreset() {
  const qc = useQueryClient();
  return useMutation<RemovePresetResult, Error, string>({
    mutationFn: (presetId: string) => removeRulePreset(presetId),
    onSuccess: (result) => {
      qc.invalidateQueries({ queryKey: [QueryKeys.SPENDING_RULES] });
      qc.invalidateQueries({ queryKey: [QueryKeys.SPENDING_RULES, "presets"] });
      const keptSuffix =
        result.keptModified > 0
          ? `, ${result.keptModified} edited rule${result.keptModified === 1 ? "" : "s"} kept`
          : "";
      toast.success(
        `Removed ${result.removed} rule${result.removed === 1 ? "" : "s"}${keptSuffix}.`,
      );
    },
    onError: () => toast.error(i18n.t("common:notifications.failed_to_remove_preset")),
  });
}
