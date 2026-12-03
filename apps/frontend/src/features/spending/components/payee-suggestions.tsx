import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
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
  Input,
  PrivacyAmount,
} from "@wealthfolio/ui";
import { Card } from "@wealthfolio/ui/components/ui/card";
import { Checkbox } from "@wealthfolio/ui/components/ui/checkbox";

import { useSettingsContext } from "@/lib/settings-provider";
import { cn } from "@/lib/utils";

import { acceptPayeeSuggestions, undoPayeeSuggestions } from "../adapters/payees";
import { usePayeeSuggestions } from "../hooks/use-payees";
import { invalidateSpendingCaches } from "../lib/invalidation";
import type { AppliedPayeeSuggestion, PayeeSuggestion } from "../types/payee";
import { MAX_PAYEE_NAME_LENGTH } from "./payee-picker";

/** The suggestions ticked when the review opens: those with the most money. */
export const PRESELECTED_SUGGESTIONS = 20;
const UNDO_DURATION = 12_000;
/**
 * Transactions per undo request, which keeps one within the web server's body
 * limit. A payee accepting created is deleted with the last of its batches.
 */
export const UNDO_BATCH = 1_000;

/**
 * Offers to review the payees found in the bank text of transactions without
 * one, as a card. Shows nothing while there are none.
 */
export function PayeeSuggestionsPrompt() {
  const { t } = useTranslation();
  const { data: suggestions = [] } = usePayeeSuggestions();
  if (suggestions.length === 0) return null;
  return (
    <Card className="p-5">
      <h2 className="text-base font-semibold tracking-tight">
        {t("spending:payeeSuggestions.promptTitle")}
      </h2>
      <PayeeSuggestionsCallout suggestions={suggestions} className="mt-1" />
    </Card>
  );
}

interface PayeeSuggestionsCalloutProps {
  suggestions: PayeeSuggestion[];
  className?: string;
}

/** How many transactions the suggestions cover, and the way to review them. */
export function PayeeSuggestionsCallout({ suggestions, className }: PayeeSuggestionsCalloutProps) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  if (suggestions.length === 0) return null;
  const count = suggestions.reduce((sum, { transactionCount }) => sum + transactionCount, 0);
  return (
    <div className={cn("flex items-center justify-between gap-3", className)}>
      <p className="text-muted-foreground min-w-0 text-sm">
        {t("spending:payeeSuggestions.promptBody", { count })}
      </p>
      <Button size="sm" variant="outline" className="shrink-0" onClick={() => setOpen(true)}>
        {t("spending:payeeSuggestions.review")}
      </Button>
      {open && <PayeeSuggestionsDialog suggestions={suggestions} onClose={() => setOpen(false)} />}
    </div>
  );
}

interface PayeeSuggestionsDialogProps {
  suggestions: PayeeSuggestion[];
  onClose: () => void;
}

/**
 * The suggestions to accept, each renamed or unticked first. Nothing is saved
 * before the user accepts, and a message offers to undo it.
 */
export function PayeeSuggestionsDialog({ suggestions, onClose }: PayeeSuggestionsDialogProps) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const { settings } = useSettingsContext();
  const currency = settings?.baseCurrency ?? "USD";
  // Only the user's renames: the list can refresh while the review is open.
  const [names, setNames] = useState(() => new Map<string, string>());
  const nameOf = ({ key, name }: PayeeSuggestion) => names.get(key) ?? name;
  const [selected, setSelected] = useState(
    () => new Set(suggestions.slice(0, PRESELECTED_SUGGESTIONS).map(({ key }) => key)),
  );
  const chosen = suggestions.filter(({ key }) => selected.has(key));
  const count = chosen.reduce((sum, { transactionCount }) => sum + transactionCount, 0);
  const valid = chosen.every((suggestion) => nameOf(suggestion).trim());

  const undo = async (applied: AppliedPayeeSuggestion[]) => {
    try {
      for (const suggestion of applied) {
        for (let start = 0; start < suggestion.activityIds.length; start += UNDO_BATCH) {
          const activityIds = suggestion.activityIds.slice(start, start + UNDO_BATCH);
          await undoPayeeSuggestions([{ ...suggestion, activityIds }]);
        }
      }
      toast.success(t("spending:payeeSuggestions.undone"));
    } catch {
      toast.error(t("spending:payeeSuggestions.undoFailed"));
    } finally {
      void invalidateSpendingCaches(queryClient);
    }
  };

  const accept = useMutation({
    mutationFn: () =>
      acceptPayeeSuggestions(
        chosen.map((suggestion) => ({ key: suggestion.key, name: nameOf(suggestion).trim() })),
      ),
    onSuccess: (applied) => {
      const set = applied.reduce((sum, { activityIds }) => sum + activityIds.length, 0);
      toast.success(t("spending:payees.setCount", { count: set }), {
        duration: UNDO_DURATION,
        action: { label: t("spending:payeeSuggestions.undo"), onClick: () => void undo(applied) },
      });
      onClose();
    },
    onError: () => toast.error(t("spending:payees.setFailed")),
    // Also after a failure: the suggestions written before it stay.
    onSettled: () => invalidateSpendingCaches(queryClient),
  });

  const toggle = (key: string, on: boolean) =>
    setSelected((current) => {
      const next = new Set(current);
      if (on) next.add(key);
      else next.delete(key);
      return next;
    });
  const allSelected = chosen.length === suggestions.length;

  return (
    <Dialog open onOpenChange={(open) => !open && !accept.isPending && onClose()}>
      <DialogContent className="flex max-h-[90dvh] flex-col sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>{t("spending:payeeSuggestions.title")}</DialogTitle>
          <DialogDescription>{t("spending:payeeSuggestions.description")}</DialogDescription>
        </DialogHeader>
        <label className="text-muted-foreground flex items-center gap-3 px-3 text-xs">
          <Checkbox
            checked={allSelected}
            indeterminate={chosen.length > 0 && !allSelected}
            onCheckedChange={(on) =>
              setSelected(new Set(on ? suggestions.map(({ key }) => key) : []))
            }
          />
          {t("spending:payeeSuggestions.selected", { count: chosen.length })}
        </label>
        <ul className="divide-border min-h-0 flex-1 divide-y overflow-y-auto rounded-md border">
          {suggestions.map((suggestion) => {
            const name = nameOf(suggestion);
            const existing =
              suggestion.payeeId && name.trim() === suggestion.name ? suggestion.payeeId : null;
            return (
              <li key={suggestion.key} className="flex items-center gap-3 px-3 py-2">
                <Checkbox
                  checked={selected.has(suggestion.key)}
                  onCheckedChange={(on) => toggle(suggestion.key, on)}
                  aria-label={t("spending:payeeSuggestions.include", { name: suggestion.name })}
                />
                <div className="min-w-0 flex-1">
                  <Input
                    value={name}
                    maxLength={MAX_PAYEE_NAME_LENGTH}
                    dir="auto"
                    aria-label={t("spending:payeeSuggestions.nameLabel", {
                      name: suggestion.name,
                    })}
                    aria-invalid={selected.has(suggestion.key) && !name.trim()}
                    className="h-8"
                    onChange={(event) =>
                      setNames((current) =>
                        new Map(current).set(suggestion.key, event.target.value),
                      )
                    }
                  />
                  <p
                    className="text-muted-foreground mt-1 truncate text-xs rtl:text-right"
                    dir="auto"
                  >
                    {existing && (
                      <span className="text-foreground me-2">
                        {t("spending:payeeSuggestions.existing")}
                      </span>
                    )}
                    {suggestion.texts.join(" · ")}
                  </p>
                </div>
                <div className="shrink-0 text-end text-sm">
                  <PrivacyAmount
                    value={suggestion.total}
                    currency={currency}
                    className="block tabular-nums"
                  />
                  <span className="text-muted-foreground text-xs">
                    {t("spending:payees.transactionCount", {
                      count: suggestion.transactionCount,
                    })}
                  </span>
                </div>
              </li>
            );
          })}
        </ul>
        {suggestions.some(({ missingRates }) => missingRates) && (
          <p className="text-muted-foreground text-xs">{t("spending:payees.missingRates")}</p>
        )}
        <DialogFooter>
          <Button variant="outline" disabled={accept.isPending} onClick={onClose}>
            {t("common:cancel")}
          </Button>
          <Button
            disabled={accept.isPending || chosen.length === 0 || !valid}
            onClick={() => accept.mutate()}
          >
            {t("spending:payeeSuggestions.accept", { count })}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
