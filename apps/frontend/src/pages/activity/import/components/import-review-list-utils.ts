import type { TFunction } from "i18next";
import type { SymbolSearchResult } from "@wealthfolio/ui";

import { quoteModeFromSearchResult } from "@/lib/asset-utils";
import type { DraftActivity } from "../context";
import { formatDraftErrors, formatDraftWarnings } from "../utils/draft-validation-messages";

// ─────────────────────────────────────────────────────────────────────────────
// Phone filter
// ─────────────────────────────────────────────────────────────────────────────

/** The phone review's segments: rows to fix, duplicates, and every row. */
export type ReviewPhoneFilter = "fix" | "duplicates" | "all";

export interface ReviewPhoneCounts {
  fix: number;
  errors: number;
  duplicates: number;
  all: number;
}

/** A row the user still has to look at: one that can't be imported, or has a warning. */
export function isDraftToFix(draft: DraftActivity): boolean {
  return draft.status === "error" || draft.status === "warning";
}

export function countReviewPhoneFilters(drafts: DraftActivity[]): ReviewPhoneCounts {
  const counts: ReviewPhoneCounts = { fix: 0, errors: 0, duplicates: 0, all: drafts.length };
  for (const draft of drafts) {
    if (draft.status === "error") counts.errors++;
    if (isDraftToFix(draft)) counts.fix++;
    else if (draft.status === "duplicate") counts.duplicates++;
  }
  return counts;
}

/**
 * What the phone's action bar counts: rows the import will add (duplicates only
 * when marked to import anyway) and rows with errors.
 */
export function countReviewReady(drafts: DraftActivity[]) {
  let ready = 0;
  let toFix = 0;
  for (const draft of drafts) {
    if (draft.status === "error") toFix += 1;
    else if (
      draft.status === "valid" ||
      draft.status === "warning" ||
      (draft.status === "duplicate" && draft.forceImport)
    )
      ready += 1;
  }
  return { ready, toFix };
}

/** Left-out (skipped) rows only show under All. */
export function filterReviewDraftsForPhone(
  drafts: DraftActivity[],
  filter: ReviewPhoneFilter,
): DraftActivity[] {
  if (filter === "fix") return drafts.filter(isDraftToFix);
  if (filter === "duplicates") return drafts.filter((draft) => draft.status === "duplicate");
  return drafts;
}

// ─────────────────────────────────────────────────────────────────────────────
// Card content
// ─────────────────────────────────────────────────────────────────────────────

export type ReviewReasonTone = "error" | "warning" | "info";

export interface ReviewReason {
  tone: ReviewReasonTone;
  text: string;
}

/** The line number the grid's # column and duplicate references use. */
export function getDraftLineNumber(draft: Pick<DraftActivity, "rowIndex">): number {
  return draft.rowIndex + 1;
}

function messagesOf(
  t: TFunction,
  draft: DraftActivity,
  source: "errors" | "warnings",
  include: (field: string) => boolean,
): string[] {
  const entries = Object.entries(draft[source] ?? {}).filter(([field]) => include(field));
  return entries.flatMap(([field, messages]) =>
    source === "errors"
      ? formatDraftErrors(t, messages, draft.localErrorMessages?.[field])
      : formatDraftWarnings(t, field, messages),
  );
}

/**
 * Why a row is not plainly importable, in words, for the line under its card.
 * Uses only what the draft carries: its validation messages, skip reason and
 * duplicate references.
 */
export function getDraftReasons(t: TFunction, draft: DraftActivity): ReviewReason[] {
  const all = () => true;
  switch (draft.status) {
    case "error": {
      const errors = messagesOf(t, draft, "errors", all);
      return (errors.length ? errors : [t("activity:import.status.error")]).map((text) => ({
        tone: "error" as const,
        text,
      }));
    }
    case "warning": {
      const warnings = messagesOf(t, draft, "warnings", all);
      return (warnings.length ? warnings : [t("activity:import.status.warning")]).map((text) => ({
        tone: "warning" as const,
        text,
      }));
    }
    case "duplicate":
      return [getDuplicateReason(t, draft)];
    case "skipped":
      return [{ tone: "info", text: draft.skipReason || t("activity:import.status.skipped") }];
    default:
      return [];
  }
}

function getDuplicateReason(t: TFunction, draft: DraftActivity): ReviewReason {
  if (draft.forceImport) {
    return { tone: "warning", text: t("activity:import.status.forcedDuplicate") };
  }
  if (typeof draft.duplicateOfLineNumber === "number") {
    return {
      tone: "info",
      text: t("activity:import.status.duplicateOfLine", { line: draft.duplicateOfLineNumber }),
    };
  }
  if (draft.duplicateOfId) {
    return { tone: "info", text: t("activity:import.status.duplicateExisting") };
  }
  return { tone: "info", text: t("activity:import.status.duplicate") };
}

/**
 * Messages the row editor can't place next to a field it shows: a general
 * error, a duplicate or skip reason.
 */
export function getDraftGeneralReasons(
  t: TFunction,
  draft: DraftActivity,
  fieldsShown: ReadonlySet<string>,
): ReviewReason[] {
  const elsewhere = (field: string) => !fieldsShown.has(field);
  return [
    ...messagesOf(t, draft, "errors", elsewhere).map((text) => ({ tone: "error" as const, text })),
    ...messagesOf(t, draft, "warnings", elsewhere).map((text) => ({
      tone: "warning" as const,
      text,
    })),
    ...(draft.status === "duplicate" || draft.status === "skipped"
      ? getDraftReasons(t, draft)
      : []),
  ];
}

/** A draft number as typed in the file or the grid; null when it isn't one. */
export function parseDraftNumber(value: string | number | null | undefined): number | null {
  if (value == null) return null;
  if (typeof value === "number") return Number.isFinite(value) ? value : null;
  const trimmed = value.trim();
  if (!trimmed) return null;
  const parsed = Number(trimmed);
  return Number.isFinite(parsed) ? parsed : null;
}

/** The amount a card shows: the row's amount, else quantity × unit price. */
export function getDraftDisplayAmount(draft: DraftActivity): number | null {
  const amount = parseDraftNumber(draft.amount);
  if (amount !== null) return amount;
  const quantity = parseDraftNumber(draft.quantity);
  const unitPrice = parseDraftNumber(draft.unitPrice);
  return quantity !== null && unitPrice !== null ? quantity * unitPrice : null;
}

// ─────────────────────────────────────────────────────────────────────────────
// Symbol choice
// ─────────────────────────────────────────────────────────────────────────────

/**
 * The draft update for a symbol picked from search, as the review grid's
 * symbol cell makes it: canonical symbol, its currency and asset identity.
 */
export function buildSymbolSelectionUpdates(
  draft: DraftActivity,
  result: SymbolSearchResult,
  fallbackCurrency: string,
): Partial<DraftActivity> {
  const currency = result.currency ?? draft.currency ?? fallbackCurrency;
  return {
    symbol: (result.canonicalSymbol || result.symbol).trim().toUpperCase(),
    currency,
    currencySource: result.currency ? "resolved" : draft.currencySource,
    exchangeMic: result.canonicalExchangeMic || result.exchangeMic,
    quoteCcy: result.currency ?? draft.quoteCcy,
    instrumentType: result.quoteType,
    quoteMode: quoteModeFromSearchResult(result),
    providerId: result.providerId,
    providerSymbol: result.providerSymbol,
    symbolName: result.longName || result.shortName,
    assetId: undefined,
    importAssetKey: undefined,
  };
}
