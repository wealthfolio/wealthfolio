import { useTranslation } from "react-i18next";

import { Button, Icons } from "@wealthfolio/ui";
import type { ComponentProps } from "react";

import { PhoneSelectionAction, PhoneSelectionBar } from "@/components/phone-selection";

import type { NetSummary } from "../types/cash-activity";
import type { PayeeValue } from "../types/payee";
import { PayeePopover } from "./payee-picker";
import { QuickCategorizePopover, type QuickCategorizeScope } from "./quick-categorize-popover";
import { QuickEventPopover } from "./quick-event-popover";
import { NetReadout } from "./transactions-filter-bar";

interface TransactionsBulkBarProps {
  selectedCount: number;
  categoryScope: QuickCategorizeScope | null;
  onCategorize: (taxonomyId: string, categoryId: string) => void;
  onTagEvent: (eventId: string | null) => void;
  onSetPayee: (payee: PayeeValue | null) => void;
  /** Offered when a selected transaction's payee was set by hand. */
  onResumePayee?: () => void;
  onDelete: () => void;
  onClearSelection: () => void;
  /** How many selected transactions need review; Approve shows when any do. */
  reviewCount?: number;
  onApprove?: () => void;
}

export function TransactionsBulkBar({
  selectedCount,
  categoryScope,
  onCategorize,
  onTagEvent,
  onSetPayee,
  onResumePayee,
  onDelete,
  onClearSelection,
  reviewCount = 0,
  onApprove,
}: TransactionsBulkBarProps) {
  const { t } = useTranslation();
  return (
    <div
      role="region"
      aria-label={t("spending:transactions.bulkActions")}
      className="bg-muted/40 ring-border flex flex-wrap items-center justify-between gap-2 rounded-md px-3 py-2 ring-1"
    >
      <div className="text-foreground flex items-center gap-2 text-sm">
        <Icons.Check className="h-4 w-4" aria-hidden="true" />
        <span className="font-medium">
          {t("spending:transactions.selectedCount", { count: selectedCount })}
        </span>
      </div>
      {/* Wraps: on a phone these five buttons do not fit beside the count, and
          without it the last one is cut off at the edge of the screen. */}
      <div className="flex flex-wrap items-center gap-2">
        {onApprove && reviewCount > 0 && (
          <Button size="sm" variant="outline" onClick={onApprove}>
            <Icons.Check className="me-1.5 h-3.5 w-3.5" aria-hidden="true" />
            {t("activity:datagrid.approve_count", { count: reviewCount })}
          </Button>
        )}
        {categoryScope ? (
          <QuickCategorizePopover
            align="end"
            scope={categoryScope}
            onSelect={onCategorize}
            trigger={
              <Button size="sm" variant="default">
                <Icons.Tag className="me-1.5 h-3.5 w-3.5" aria-hidden="true" />
                {t("spending:transactions.categorize")}
              </Button>
            }
          />
        ) : (
          <Button
            size="sm"
            variant="default"
            disabled
            title={t("spending:transactions.categorizeHint")}
          >
            <Icons.Tag className="me-1.5 h-3.5 w-3.5" aria-hidden="true" />
            {t("spending:transactions.categorize")}
          </Button>
        )}
        <PayeePopover
          canCreate
          onSelect={onSetPayee}
          onClear={() => onSetPayee(null)}
          onResume={onResumePayee}
          trigger={
            <Button size="sm" variant="outline">
              <Icons.Store className="me-1.5 h-3.5 w-3.5" aria-hidden="true" />
              {t("spending:payees.set")}
            </Button>
          }
        />
        <QuickEventPopover
          align="end"
          onSelect={(eventId) => onTagEvent(eventId)}
          onClear={() => onTagEvent(null)}
          trigger={
            <Button size="sm" variant="outline">
              <Icons.Calendar className="me-1.5 h-3.5 w-3.5" aria-hidden="true" />
              {t("spending:transactions.tagEvent")}
            </Button>
          }
        />
        <Button
          size="sm"
          variant="outline"
          className="text-destructive hover:bg-destructive-subtle hover:text-destructive-subtle-foreground"
          onClick={onDelete}
        >
          <Icons.Trash className="me-1.5 h-3.5 w-3.5" aria-hidden="true" />
          {t("common:delete")}
        </Button>
        <Button size="sm" variant="ghost" onClick={onClearSelection}>
          {t("common:clear")}
        </Button>
      </div>
    </div>
  );
}

/** The same actions on a phone. */
export function TransactionsPhoneBulkBar({
  selectedCount,
  net,
  categoryScope,
  onCategorize,
  onTagEvent,
  onSetPayee,
  onResumePayee,
  onDelete,
  onDone,
  allSelected,
  onToggleSelectAll,
  reviewCount = 0,
  onApprove,
}: Omit<TransactionsBulkBarProps, "onClearSelection"> &
  Pick<ComponentProps<typeof PhoneSelectionBar>, "onDone" | "allSelected" | "onToggleSelectAll"> & {
    /** What the selected transactions add up to. */
    net: NetSummary;
  }) {
  const { t } = useTranslation();
  const disabled = selectedCount === 0;
  const categorize = (
    <PhoneSelectionAction
      icon={Icons.Tag}
      label={t("spending:transactions.categorize")}
      disabled={disabled || !categoryScope}
    />
  );
  return (
    <PhoneSelectionBar
      selectedCount={selectedCount}
      allSelected={allSelected}
      onToggleSelectAll={onToggleSelectAll}
      onDone={onDone}
      readout={
        <NetReadout
          label={<span className="sr-only">{t("spending:filters.selectedNet")}</span>}
          net={net}
        />
      }
      hint={
        selectedCount > 0 && !categoryScope ? t("spending:transactions.categorizeHint") : undefined
      }
    >
      {onApprove && reviewCount > 0 && (
        <PhoneSelectionAction
          icon={Icons.Check}
          label={t("activity:datagrid.approve_count", { count: reviewCount })}
          onClick={onApprove}
        />
      )}
      {categoryScope ? (
        <QuickCategorizePopover
          scope={categoryScope}
          onSelect={onCategorize}
          trigger={categorize}
        />
      ) : (
        categorize
      )}
      <PayeePopover
        canCreate
        onSelect={onSetPayee}
        onClear={() => onSetPayee(null)}
        onResume={onResumePayee}
        trigger={
          <PhoneSelectionAction
            icon={Icons.Store}
            label={t("spending:payees.set")}
            disabled={disabled}
          />
        }
      />
      <QuickEventPopover
        onSelect={(eventId) => onTagEvent(eventId)}
        onClear={() => onTagEvent(null)}
        trigger={
          <PhoneSelectionAction
            icon={Icons.Calendar}
            label={t("spending:transactions.tagEvent")}
            disabled={disabled}
          />
        }
      />
      <PhoneSelectionAction
        icon={Icons.Trash}
        label={t("common:delete")}
        disabled={disabled}
        onClick={onDelete}
        className="text-destructive hover:text-destructive"
      />
    </PhoneSelectionBar>
  );
}
