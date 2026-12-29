import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import {
  Alert,
  AlertAction,
  AlertTitle,
  Badge,
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Icons,
  Input,
  PrivacyAmount,
  Skeleton,
  useDateFormatting,
} from "@wealthfolio/ui";
import { Card } from "@wealthfolio/ui/components/ui/card";

import { activityTexts } from "@/lib/activity-utils";
import { backendError } from "@/lib/backend-error";
import { QueryKeys } from "@/lib/query-keys";
import { useSettingsContext } from "@/lib/settings-provider";
import { cn } from "@/lib/utils";

import { searchCashActivities } from "../adapters/cash-activities";
import { acceptPayeeSuggestions, undoPayeeSuggestions } from "../adapters/payees";
import { usePayeeBrands, usePayeeIndex, usePayees, usePayeeSuggestions } from "../hooks/use-payees";
import { invalidateSpendingCaches } from "../lib/invalidation";
import { payeeNamed, payeeUndoToast, sameName } from "../lib/payee";
import type { AppliedPayeeSuggestion, PayeeSuggestion } from "../types/payee";
import { PayeeAvatar } from "./payee-avatar";
import { MAX_PAYEE_NAME_LENGTH } from "./payee-picker";
import { SelectionCheckbox } from "@/components/selection-checkbox";
import { findSuggestedPayeeRules, useOpenSuggestedPayeeRules } from "./suggested-payee-rules";

/**
 * The suggestions ticked when the review opens: those with the most money,
 * leaving out those whose texts say money was moved, which may name one of
 * the user's own accounts.
 */
export const PRESELECTED_SUGGESTIONS = 20;
/**
 * Transactions per undo request, which keeps one within the web server's body
 * limit. A payee accepting created is deleted with the last of its batches.
 */
export const UNDO_BATCH = 1_000;

/**
 * What was accepted, as the fewest undo requests of at most
 * {@link UNDO_BATCH} transactions each: one, unless the accept was large.
 */
export function undoRequests(applied: AppliedPayeeSuggestion[]): AppliedPayeeSuggestion[][] {
  const requests: AppliedPayeeSuggestion[][] = [];
  let room = 0;
  for (const suggestion of applied) {
    let rest = suggestion.activityIds;
    while (rest.length > 0) {
      if (room === 0) {
        requests.push([]);
        room = UNDO_BATCH;
      }
      const activityIds = rest.slice(0, room);
      requests[requests.length - 1].push({ ...suggestion, activityIds });
      room -= activityIds.length;
      rest = rest.slice(activityIds.length);
    }
  }
  return requests;
}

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
  /** Stands out, for where nothing shows until transactions have payees. */
  prominent?: boolean;
  className?: string;
}

/** How many transactions the suggestions cover, and the way to review them. */
export function PayeeSuggestionsCallout({
  suggestions,
  prominent = false,
  className,
}: PayeeSuggestionsCalloutProps) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  if (suggestions.length === 0) return null;
  const count = suggestions.reduce((sum, { transactionCount }) => sum + transactionCount, 0);
  const body = t("spending:payeeSuggestions.promptBody", { count });
  const dialog = open && (
    <PayeeSuggestionsDialog suggestions={suggestions} onClose={() => setOpen(false)} />
  );
  // The dialog stays in one place, so a switch between the two looks while
  // it is open keeps what was renamed or unticked.
  return (
    <>
      {prominent ? (
        <Alert variant="warning" role="status" className={cn("px-3 py-2", className)}>
          <Icons.Sparkles aria-hidden="true" />
          <AlertTitle className="font-normal">{body}</AlertTitle>
          <AlertAction>
            <Button size="sm" onClick={() => setOpen(true)}>
              {t("spending:payeeSuggestions.review")}
            </Button>
          </AlertAction>
        </Alert>
      ) : (
        <div className={cn("flex items-center justify-between gap-3", className)}>
          <p className="text-muted-foreground min-w-0 text-sm">{body}</p>
          <Button size="sm" variant="outline" className="shrink-0" onClick={() => setOpen(true)}>
            {t("spending:payeeSuggestions.review")}
          </Button>
        </div>
      )}
      {dialog}
    </>
  );
}

/** The transactions of a suggestion listed at most, newest first. */
export const SUGGESTION_TRANSACTIONS_SHOWN = 50;

interface SuggestionTransactionsProps {
  activityIds: string[];
}

/** The transactions a suggestion would get its payee on, loaded when opened. */
function SuggestionTransactions({ activityIds }: SuggestionTransactionsProps) {
  const { t } = useTranslation();
  const { formatDate } = useDateFormatting();
  const shown = activityIds.slice(0, SUGGESTION_TRANSACTIONS_SHOWN);
  const { data, isError } = useQuery({
    queryKey: [QueryKeys.SPENDING_TRANSACTIONS, "payee-suggestion", shown],
    queryFn: () =>
      searchCashActivities({
        activityIds: shown,
        sortBy: "date",
        sortDir: "desc",
        limit: SUGGESTION_TRANSACTIONS_SHOWN,
      }),
  });
  const more = activityIds.length - shown.length;
  return (
    <div className="bg-muted/40 ms-7 mt-2 rounded-md px-3 py-1 text-xs">
      {isError ? (
        <p className="text-muted-foreground py-1.5">
          {t("spending:payeeSuggestions.transactionsFailed")}
        </p>
      ) : !data ? (
        <Skeleton className="my-1.5 h-4" />
      ) : (
        <ul className="divide-border/60 divide-y">
          {data.items.map((activity) => {
            const { description, note } = activityTexts(activity.description, activity.notes);
            return (
              <li key={activity.id} className="flex items-center gap-3 py-1.5">
                <span className="text-muted-foreground shrink-0 tabular-nums">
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
      )}
      {more > 0 && (
        <p className="text-muted-foreground py-1.5">
          {t("spending:payeeSuggestions.moreTexts", { count: more })}
        </p>
      )}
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
  const { data: payees = [] } = usePayees();
  const payeeIndex = usePayeeIndex();
  const { data: brands = [] } = usePayeeBrands();
  const openSuggestedRules = useOpenSuggestedPayeeRules();
  // Only the user's renames: the list can refresh while the review is open.
  const [names, setNames] = useState(() => new Map<string, string>());
  const nameOf = ({ key, name }: PayeeSuggestion) => names.get(key) ?? name;
  const [selected, setSelected] = useState(
    () =>
      new Set(
        suggestions
          .filter(({ transfer }) => !transfer)
          .slice(0, PRESELECTED_SUGGESTIONS)
          .map(({ key }) => key),
      ),
  );
  const chosen = suggestions.filter(({ key }) => selected.has(key));
  const count = chosen.reduce((sum, { transactionCount }) => sum + transactionCount, 0);
  const valid = chosen.every((suggestion) => nameOf(suggestion).trim());

  const undo = async (applied: AppliedPayeeSuggestion[]) => {
    try {
      for (const request of undoRequests(applied)) await undoPayeeSuggestions(request);
      toast.success(t("spending:payeeSuggestions.undone"));
    } catch {
      toast.error(t("spending:payeeSuggestions.undoFailed"));
    } finally {
      void invalidateSpendingCaches(queryClient);
    }
  };

  const accept = useMutation({
    mutationFn: async () => {
      const applied = await acceptPayeeSuggestions(
        chosen.map((suggestion) => ({ key: suggestion.key, name: nameOf(suggestion).trim() })),
      );
      // The rules suggested after: the payees stay set if they cannot be read.
      // A payee set on transactions of a transfer suggestion keeps that flag.
      const transferRows = new Set(
        chosen.filter(({ transfer }) => transfer).flatMap(({ activityIds }) => activityIds),
      );
      const rules = openSuggestedRules
        ? await findSuggestedPayeeRules(
            applied.map(({ payeeId, activityIds }) => ({
              payeeId,
              transfer: activityIds.some((id) => transferRows.has(id)),
            })),
          ).catch(() => [])
        : [];
      return { applied, rules };
    },
    onSuccess: ({ applied, rules }) => {
      const set = applied.reduce((sum, { activityIds }) => sum + activityIds.length, 0);
      // Opening the rules closes this message; it comes back, with Undo, when
      // no rule is created. Rules created would set the payees again.
      const done = () =>
        toast.success(t("spending:payees.setCount", { count: set }), {
          ...payeeUndoToast(t, () => void undo(applied)),
          ...(openSuggestedRules &&
            rules.length > 0 && {
              cancel: {
                label: t("spending:payeeSuggestions.createRules"),
                onClick: () => openSuggestedRules(rules, { onSkip: done }),
              },
            }),
        });
      done();
      onClose();
    },
    // Each suggestion is written on its own: after a timeout some may be.
    onError: (error) =>
      toast.error(
        backendError(error)?.outcomeUnknown
          ? t("spending:payeeSuggestions.acceptUnknown")
          : t("spending:payees.setFailed"),
      ),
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
  // The suggestions whose transactions are listed.
  const [opened, setOpened] = useState(() => new Set<string>());
  const toggleOpened = (key: string) =>
    setOpened((current) => {
      const next = new Set(current);
      if (!next.delete(key)) next.add(key);
      return next;
    });

  return (
    <Dialog open onOpenChange={(open) => !open && !accept.isPending && onClose()}>
      <DialogContent className="flex max-h-[90dvh] flex-col sm:max-w-2xl">
        {/* Only the list gives way when the dialog is short. */}
        <DialogHeader className="shrink-0">
          <DialogTitle>{t("spending:payeeSuggestions.title")}</DialogTitle>
          <DialogDescription>{t("spending:payeeSuggestions.description")}</DialogDescription>
        </DialogHeader>
        <div className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-lg border">
          <label className="bg-muted/40 text-muted-foreground flex shrink-0 items-center gap-3 border-b px-4 py-2.5 text-xs">
            <SelectionCheckbox
              checked={allSelected}
              indeterminate={chosen.length > 0 && !allSelected}
              onCheckedChange={(on) =>
                setSelected(new Set(on ? suggestions.map(({ key }) => key) : []))
              }
            />
            {t("spending:payeeSuggestions.selected", { count: chosen.length })}
          </label>
          <ul className="divide-border min-h-0 flex-1 divide-y overflow-y-auto">
            {suggestions.map((suggestion) => {
              const name = nameOf(suggestion);
              const included = selected.has(suggestion.key);
              // Accepting adds to the payee that has the name, also by a name
              // it had before a merge, else creates one with the brand of its
              // name. The found name comes with the payee it resolves to.
              const existing =
                sameName(name, suggestion.name) && suggestion.payeeId
                  ? payeeIndex?.get(suggestion.payeeId)
                  : name.trim()
                    ? payeeNamed(payees, name)
                    : undefined;
              const brand = brands.find((candidate) => sameName(candidate.name, name));
              const [text, ...others] = suggestion.texts;
              const open = opened.has(suggestion.key);
              return (
                <li key={suggestion.key} className="px-4 py-2.5">
                  <div className="flex items-center gap-3">
                    <SelectionCheckbox
                      checked={included}
                      onCheckedChange={(on) => toggle(suggestion.key, on)}
                      aria-label={t("spending:payeeSuggestions.include", { name: suggestion.name })}
                    />
                    <div
                      className={cn(
                        "flex min-w-0 flex-1 items-center gap-3 transition-opacity",
                        !included && "opacity-50",
                      )}
                    >
                      {/* On a phone the name needs the room. */}
                      <PayeeAvatar
                        payee={existing ?? { name, brandLogo: brand?.logo }}
                        className="size-8 max-sm:hidden"
                      />
                      <div className="min-w-0 flex-1">
                        {/* Reads as the name until it is pointed at or focused. */}
                        <Input
                          value={name}
                          maxLength={MAX_PAYEE_NAME_LENGTH}
                          dir="auto"
                          aria-label={t("spending:payeeSuggestions.nameLabel", {
                            name: suggestion.name,
                          })}
                          aria-invalid={included && !name.trim()}
                          className="focus-visible:bg-input-bg -ms-2 border-transparent bg-transparent px-2 font-medium shadow-none [--input-height:1.75rem] hover:border-(color:--field-border) focus-visible:border-(color:--field-border) rtl:text-right dark:bg-transparent"
                          onChange={(event) =>
                            setNames((current) =>
                              new Map(current).set(suggestion.key, event.target.value),
                            )
                          }
                        />
                        <p className="text-muted-foreground flex min-w-0 items-center gap-1.5 text-xs">
                          {existing && (
                            <Badge
                              variant="secondary"
                              className="text-foreground h-auto max-w-[60%] shrink-0 rounded-sm px-1 font-normal break-words whitespace-normal"
                            >
                              {/* A name it had before a merge says which payee it goes to. */}
                              {sameName(existing.name, name)
                                ? t("spending:payeeSuggestions.existing")
                                : t("spending:payeeSuggestions.existingNamed", {
                                    name: existing.name,
                                  })}
                            </Badge>
                          )}
                          <span
                            className="truncate rtl:text-right"
                            dir="auto"
                            title={suggestion.texts.join("\n")}
                          >
                            {text}
                          </span>
                          {others.length > 0 && (
                            <span className="shrink-0">
                              {t("spending:payeeSuggestions.moreTexts", { count: others.length })}
                            </span>
                          )}
                        </p>
                      </div>
                      <div className="shrink-0 text-end">
                        <PrivacyAmount
                          value={suggestion.total}
                          currency={currency}
                          className="block text-sm tabular-nums"
                        />
                        <button
                          type="button"
                          aria-expanded={open}
                          aria-label={t("spending:payeeSuggestions.showTransactions", {
                            name: suggestion.name,
                          })}
                          className="text-muted-foreground hover:text-foreground focus-visible:ring-ring ms-auto flex items-center gap-0.5 rounded-sm text-xs underline-offset-2 hover:underline focus-visible:ring-2 focus-visible:outline-none"
                          onClick={() => toggleOpened(suggestion.key)}
                        >
                          {t("spending:payees.transactionCount", {
                            count: suggestion.transactionCount,
                          })}
                          <Icons.ChevronDown
                            aria-hidden="true"
                            className={cn("size-3 transition-transform", open && "rotate-180")}
                          />
                        </button>
                      </div>
                    </div>
                  </div>
                  {open && <SuggestionTransactions activityIds={suggestion.activityIds} />}
                </li>
              );
            })}
          </ul>
        </div>
        {suggestions.some(({ missingRates }) => missingRates) && (
          <p className="text-muted-foreground text-xs">{t("spending:payees.missingRates")}</p>
        )}
        <DialogFooter className="shrink-0">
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
