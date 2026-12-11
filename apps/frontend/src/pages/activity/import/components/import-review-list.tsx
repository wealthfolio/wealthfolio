import { useCallback, useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useVirtualizer } from "@tanstack/react-virtual";
import { parseISO, isValid } from "date-fns";
import {
  Alert,
  AlertAction,
  AlertDescription,
  AlertTitle,
  AmountDisplay,
  AnimatedToggleGroup,
  Button,
  CurrencyInput,
  Icons,
  ResponsiveSelect,
  useDateFormatting,
  useNumberFormatting,
} from "@wealthfolio/ui";
import { Card } from "@wealthfolio/ui/components/ui/card";

import { TickerAvatar } from "@/components/ticker-avatar";
import { SelectionCheckbox } from "@/features/spending/components/selection-checkbox";
import { useAccounts } from "@/hooks/use-accounts";
import {
  observeCurrentScrollOffset,
  useVirtualScrollContainer,
} from "@/hooks/use-virtual-scroll-container";
import { localizeActivityTypeName } from "@/lib/activity-utils";
import type { DraftActivity } from "../context";
import { DEFAULT_ACTIVITY_IMPORT_PROFILE } from "../utils/activity-import-profile";
import type { ImportReviewGridProps } from "./import-review-grid";
import {
  getDraftDisplayAmount,
  getDraftLineNumber,
  getDraftReasons,
  parseDraftNumber,
  type ReviewPhoneCounts,
  type ReviewPhoneFilter,
  type ReviewReason,
} from "./import-review-list-utils";
import { ImportReviewRowEditor, ReviewReasonLines } from "./import-review-row-editor";

/** Starting height of a card; each reports its real height once measured. */
const CARD_HEIGHT = 104;
/** `space-y-2`, moved into the virtualizer's layout maths. */
const CARD_GAP = 8;
/** Cards kept mounted past the viewport edge, so a fast flick stays painted. */
const OVERSCAN = 5;

// ─────────────────────────────────────────────────────────────────────────────
// Card
// ─────────────────────────────────────────────────────────────────────────────

export interface ReviewRowCardProps {
  avatarSymbol: string;
  exchangeMic?: string;
  instrumentType?: string;
  title: ReactNode;
  amount: ReactNode;
  subtitle?: ReactNode;
  /** Short facts for the third line, such as the date and the quantity. */
  meta: ReactNode[];
  line: number;
  reasons?: ReviewReason[];
  selectionMode?: boolean;
  selected?: boolean;
  selectable?: boolean;
  onToggleSelect?: () => void;
  /** Opens the row's editor; without it the card is read-only. */
  onOpen?: () => void;
}

/** The compact activity card, with the row's file line and why it needs a look. */
export function ReviewRowCard({
  avatarSymbol,
  exchangeMic,
  instrumentType,
  title,
  amount,
  subtitle,
  meta,
  line,
  reasons = [],
  selectionMode = false,
  selected = false,
  selectable = true,
  onToggleSelect,
  onOpen,
}: ReviewRowCardProps) {
  const { t } = useTranslation();
  const content = (
    <>
      <TickerAvatar
        symbol={avatarSymbol}
        exchangeMic={exchangeMic}
        instrumentType={instrumentType}
        className="h-10 w-10 flex-shrink-0"
      />
      <div className="min-w-0 flex-1">
        <div className="flex items-baseline justify-between gap-2">
          <p className="flex min-w-0 items-center gap-1.5 font-semibold">
            <span dir="auto" className="truncate rtl:text-right">
              {title}
            </span>
          </p>
          <span className="shrink-0 text-sm font-semibold tabular-nums">{amount}</span>
        </div>
        {subtitle ? <p className="text-muted-foreground truncate text-xs">{subtitle}</p> : null}
        {/* Wraps rather than cutting each item short: a holding has date, shares and cost */}
        <div className="text-muted-foreground mt-0.5 flex flex-wrap items-center gap-1.5 text-xs">
          {meta.map((item, index) => (
            <span key={index} className="contents">
              {index > 0 && <span aria-hidden="true">•</span>}
              <span className="max-w-full truncate">{item}</span>
            </span>
          ))}
          <span className="ms-auto shrink-0 tabular-nums">
            {t("activity:import.phone.review.line", { line })}
          </span>
        </div>
        <ReviewReasonLines reasons={reasons} className="mt-1.5" />
      </div>
    </>
  );
  const handleActivate = selectionMode ? onToggleSelect : onOpen;

  return (
    <Card data-state={selected ? "selected" : undefined} className="p-3">
      <div className="flex items-center gap-3">
        {selectionMode && (
          <SelectionCheckbox
            checked={selected}
            disabled={!selectable}
            onCheckedChange={() => onToggleSelect?.()}
            aria-label={t("activity:import.columns.selectRow")}
            className="shrink-0"
          />
        )}
        {handleActivate ? (
          <button
            type="button"
            onClick={handleActivate}
            disabled={selectionMode && !selectable}
            className="focus-visible:outline-ring flex min-w-0 flex-1 items-center gap-3 rounded-md text-start focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-solid"
          >
            {content}
          </button>
        ) : (
          <div className="flex min-w-0 flex-1 items-center gap-3">{content}</div>
        )}
      </div>
    </Card>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Virtualized list on the page's scroll
// ─────────────────────────────────────────────────────────────────────────────

interface VirtualReviewCardsProps<T> {
  items: T[];
  getKey: (item: T) => string | number;
  renderItem: (item: T) => ReactNode;
}

/**
 * Cards virtualized against the page's own scroll, as the phone activity list
 * is, so the list never scrolls inside the page.
 */
export function VirtualReviewCards<T>({ items, getKey, renderItem }: VirtualReviewCardsProps<T>) {
  const { listRef, scrollElement, scrollMargin } = useVirtualScrollContainer();
  const getItemKey = useCallback(
    (index: number) => (items[index] ? getKey(items[index]) : index),
    [items, getKey],
  );
  const virtualizer = useVirtualizer({
    count: items.length,
    getScrollElement: () => scrollElement,
    observeElementOffset: observeCurrentScrollOffset,
    estimateSize: () => CARD_HEIGHT,
    getItemKey,
    overscan: OVERSCAN,
    scrollMargin,
    gap: CARD_GAP,
  });

  return (
    <div
      ref={listRef}
      className="relative w-full"
      /* Cards are recycled as the page scrolls; the browser must not anchor to one. */
      style={{ height: virtualizer.getTotalSize(), overflowAnchor: "none" }}
    >
      {virtualizer.getVirtualItems().map((virtualItem) => {
        const item = items[virtualItem.index];
        if (item === undefined) return null;
        return (
          <div
            key={virtualItem.key}
            data-index={virtualItem.index}
            ref={virtualizer.measureElement}
            className="absolute start-0 top-0 w-full"
            style={{ transform: `translateY(${virtualItem.start - scrollMargin}px)` }}
          >
            {renderItem(item)}
          </div>
        );
      })}
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Banner and filter (the review step's phone header)
// ─────────────────────────────────────────────────────────────────────────────

export function ImportReviewFixBanner({
  count,
  onLeaveOut,
}: {
  count: number;
  onLeaveOut?: () => void;
}) {
  const { t } = useTranslation();
  if (count === 0) return null;
  return (
    <Alert variant="destructive" role="status" className="px-3 py-2">
      <Icons.AlertCircle />
      <AlertTitle className="font-normal">
        {t("activity:import.phone.review.cantImportTitle", { count })}
      </AlertTitle>
      <AlertDescription className="text-xs">
        {t("activity:import.phone.review.cantImportDescription")}
      </AlertDescription>
      {onLeaveOut && (
        <AlertAction>
          <Button size="sm" variant="outline" onClick={onLeaveOut}>
            {t("activity:import.phone.review.leaveOut")}
          </Button>
        </AlertAction>
      )}
    </Alert>
  );
}

export function ImportReviewPhoneFilter({
  value,
  counts,
  onValueChange,
}: {
  value: ReviewPhoneFilter;
  counts: ReviewPhoneCounts;
  onValueChange: (value: ReviewPhoneFilter) => void;
}) {
  const { t } = useTranslation();
  const { formatDecimal } = useNumberFormatting();
  const label = (text: string, count: number) => (
    <>
      {text}{" "}
      <span className="text-muted-foreground tabular-nums">
        {formatDecimal(count, { maximumFractionDigits: 0 })}
      </span>
    </>
  );
  return (
    <AnimatedToggleGroup<ReviewPhoneFilter>
      variant="secondary"
      size="sm"
      className="flex w-full [&>button]:flex-1"
      aria-label={t("activity:import.phone.review.filterLabel")}
      value={value}
      onValueChange={onValueChange}
      items={[
        { value: "fix", label: label(t("activity:import.phone.review.filterToFix"), counts.fix) },
        {
          value: "duplicates",
          label: label(t("activity:import.review.statusDuplicates"), counts.duplicates),
        },
        { value: "all", label: label(t("activity:date_list.filter_all"), counts.all) },
      ]}
    />
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// List
// ─────────────────────────────────────────────────────────────────────────────

const getDraftKey = (draft: DraftActivity) => draft.rowIndex;
const NO_ROWS: number[] = [];

export interface ImportReviewListProps extends Omit<ImportReviewGridProps, "gridHeight"> {
  /** The words before "Select" above the list, such as "31 rows to fix". */
  summary?: ReactNode;
}

/**
 * The review grid as a phone list: one card per row, an editor sheet on tap,
 * and the spending list's select mode for the grid's bulk actions.
 */
export function ImportReviewList({
  drafts,
  nonSelectableRowIndexes = NO_ROWS,
  onDraftUpdate,
  selectedRows,
  onSelectionChange,
  onBulkSkip,
  onBulkUnskip,
  onBulkForceImport,
  onBulkSetCurrency,
  onBulkSetAccount,
  importProfile = DEFAULT_ACTIVITY_IMPORT_PROFILE,
  summary,
}: ImportReviewListProps) {
  const { t } = useTranslation();
  const { formatDate } = useDateFormatting();
  const { formatQuantity } = useNumberFormatting();
  const { accounts } = useAccounts({ filterActive: true, includeArchived: false });
  const accountNameById = useMemo(
    () => new Map(accounts.map((account) => [account.id, account.name])),
    [accounts],
  );

  const [selectionMode, setSelectionMode] = useState(false);
  const [editor, setEditor] = useState<{ draft: DraftActivity | null; open: boolean; key: number }>(
    { draft: null, open: false, key: 0 },
  );

  const nonSelectable = useMemo(() => new Set(nonSelectableRowIndexes), [nonSelectableRowIndexes]);
  const selectableRowIndexes = useMemo(
    () => drafts.filter((draft) => !nonSelectable.has(draft.rowIndex)).map((d) => d.rowIndex),
    [drafts, nonSelectable],
  );
  const selectedSet = useMemo(() => new Set(selectedRows), [selectedRows]);
  // Only rows in view act: a selection made under another filter stays out of it.
  const selectedDrafts = useMemo(
    () => drafts.filter((draft) => selectedSet.has(draft.rowIndex)),
    [drafts, selectedSet],
  );
  const selectedRowIndexes = selectedDrafts.map((draft) => draft.rowIndex);
  const allSelected =
    selectableRowIndexes.length > 0 &&
    selectableRowIndexes.every((rowIndex) => selectedSet.has(rowIndex));

  const hasBulkActions = Boolean(
    onBulkSkip || onBulkUnskip || onBulkForceImport || onBulkSetAccount || onBulkSetCurrency,
  );
  const canLeaveOut = onBulkSkip && selectedDrafts.some((draft) => draft.status !== "skipped");
  const canInclude = onBulkUnskip && selectedDrafts.some((draft) => draft.status === "skipped");
  const canForceImport =
    onBulkForceImport &&
    selectedDrafts.some((draft) => draft.status === "duplicate" && !draft.forceImport);

  const exitSelectionMode = () => {
    setSelectionMode(false);
    onSelectionChange([]);
  };
  const toggleRow = (rowIndex: number) =>
    onSelectionChange(
      selectedSet.has(rowIndex)
        ? selectedRows.filter((selected) => selected !== rowIndex)
        : [...selectedRows, rowIndex],
    );
  const runBulk = (action: (rowIndexes: number[]) => void) => {
    action(selectedRowIndexes);
    exitSelectionMode();
  };

  const openEditor = (draft: DraftActivity) =>
    setEditor((current) => ({ draft, open: true, key: current.key + 1 }));

  const renderCard = (draft: DraftActivity) => {
    const isCash = !draft.symbol?.trim() || draft.symbol.toUpperCase().startsWith("$CASH");
    const amount = getDraftDisplayAmount(draft);
    const date = draft.activityDate as string | Date | undefined;
    const parsedDate = date ? (date instanceof Date ? date : parseISO(String(date))) : null;
    const quantity = draft.quantity?.toString().trim();
    const parsedQuantity = parseDraftNumber(draft.quantity);
    const typeLabel = draft.activityType
      ? localizeActivityTypeName(t, draft.activityType)
      : (draft.typeInFile ?? "—");
    const accountName = draft.accountId
      ? (accountNameById.get(draft.accountId) ?? draft.accountId)
      : undefined;
    const meta: ReactNode[] = [
      parsedDate && isValid(parsedDate)
        ? formatDate(parsedDate, { dateStyle: "medium" })
        : String(date ?? "—"),
    ];
    if (!isCash && quantity) {
      meta.push(
        t("activity:import.phone.review.shares", {
          count: parsedQuantity ?? 0,
          quantity: parsedQuantity !== null ? formatQuantity(parsedQuantity) : quantity,
        }),
      );
    }

    return (
      <ReviewRowCard
        avatarSymbol={isCash ? "$CASH" : (draft.symbol ?? "")}
        exchangeMic={draft.exchangeMic}
        instrumentType={draft.instrumentType}
        // A bank row is told apart by who it was with, else by its statement text
        title={
          isCash
            ? draft.payee?.trim() || draft.description?.trim() || t("activity:table.cash")
            : draft.symbol
        }
        amount={
          amount === null ? (
            <span className="text-muted-foreground">—</span>
          ) : (
            <AmountDisplay
              value={amount}
              currency={draft.currency || "USD"}
              displayCurrency={Boolean(draft.currency)}
            />
          )
        }
        subtitle={accountName ? `${typeLabel} · ${accountName}` : typeLabel}
        meta={meta}
        line={getDraftLineNumber(draft)}
        reasons={getDraftReasons(t, draft)}
        selectionMode={selectionMode}
        selected={selectedSet.has(draft.rowIndex)}
        selectable={!nonSelectable.has(draft.rowIndex)}
        onToggleSelect={() => toggleRow(draft.rowIndex)}
        onOpen={() => openEditor(draft)}
      />
    );
  };

  return (
    <div className="space-y-2">
      <div className="flex h-8 items-center gap-2 px-1">
        {selectionMode ? (
          <>
            <SelectionCheckbox
              checked={allSelected}
              indeterminate={!allSelected && selectedRowIndexes.length > 0}
              disabled={selectableRowIndexes.length === 0}
              onCheckedChange={() => onSelectionChange(allSelected ? [] : selectableRowIndexes)}
              aria-label={t("activity:import.columns.selectAllRows")}
            />
            <span className="text-muted-foreground text-xs">{t("common:select_all")}</span>
            <Button
              variant="ghost"
              size="sm"
              className="ms-auto h-7 px-2 text-xs"
              onClick={exitSelectionMode}
            >
              {t("common:cancel")}
            </Button>
          </>
        ) : (
          <>
            <span className="text-muted-foreground min-w-0 truncate text-xs">
              {summary ?? t("activity:import.review.activitiesCount", { count: drafts.length })}
            </span>
            {hasBulkActions && selectableRowIndexes.length > 0 && (
              <Button
                variant="ghost"
                size="sm"
                className="ms-auto h-7 px-2 text-xs"
                onClick={() => {
                  // Start empty: nothing picked under another segment carries in.
                  onSelectionChange([]);
                  setSelectionMode(true);
                }}
              >
                {t("common:select")}
              </Button>
            )}
          </>
        )}
      </div>

      {selectionMode && selectedDrafts.length > 0 && (
        <div
          role="region"
          aria-label={t("activity:import.phone.review.bulkActions")}
          className="bg-muted/40 ring-border flex flex-wrap items-center justify-between gap-2 rounded-md px-3 py-2 ring-1"
        >
          <div className="text-foreground flex items-center gap-2 text-sm">
            <Icons.Check className="h-4 w-4" aria-hidden="true" />
            <span className="font-medium">
              {t("activity:import.reviewToolbar.rowsSelected", { count: selectedDrafts.length })}
            </span>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            {canForceImport && (
              <Button size="sm" variant="outline" onClick={() => runBulk(onBulkForceImport)}>
                {t("activity:import.reviewToolbar.importAnyway")}
              </Button>
            )}
            {canLeaveOut && (
              <Button size="sm" variant="outline" onClick={() => runBulk(onBulkSkip)}>
                {t("activity:import.phone.review.leaveOut")}
              </Button>
            )}
            {canInclude && (
              <Button size="sm" variant="outline" onClick={() => runBulk(onBulkUnskip)}>
                {t("activity:import.phone.review.include")}
              </Button>
            )}
            {onBulkSetAccount && (
              <ResponsiveSelect
                displayMode="mobile"
                options={accounts.map((account) => ({
                  value: account.id,
                  label: account.name,
                  description: account.currency,
                }))}
                placeholder={t("activity:import.reviewToolbar.account")}
                sheetTitle={t("activity:import.reviewToolbar.setAccount")}
                onValueChange={(accountId) =>
                  runBulk((rowIndexes) => onBulkSetAccount(rowIndexes, accountId))
                }
                triggerClassName="text-foreground h-8 w-auto px-3 text-xs font-medium"
              />
            )}
            {onBulkSetCurrency && (
              <CurrencyInput
                displayMode="mobile"
                variant="outline"
                size="sm"
                placeholder={t("activity:import.reviewToolbar.currency")}
                onChange={(currency) =>
                  runBulk((rowIndexes) => onBulkSetCurrency(rowIndexes, currency))
                }
                className="text-foreground h-8 w-auto px-3 text-xs font-medium"
              />
            )}
          </div>
        </div>
      )}

      {drafts.length === 0 ? (
        <p className="text-muted-foreground py-10 text-center text-sm">
          {t("activity:import.phone.review.empty")}
        </p>
      ) : (
        <VirtualReviewCards items={drafts} getKey={getDraftKey} renderItem={renderCard} />
      )}

      <ImportReviewRowEditor
        key={editor.key}
        draft={editor.draft}
        open={editor.open}
        onOpenChange={(open) => setEditor((current) => ({ ...current, open }))}
        onDraftUpdate={onDraftUpdate}
        onLeaveOut={onBulkSkip ? (rowIndex) => onBulkSkip([rowIndex]) : undefined}
        onInclude={onBulkUnskip ? (rowIndex) => onBulkUnskip([rowIndex]) : undefined}
        importProfile={importProfile}
        accounts={accounts}
      />
    </div>
  );
}
