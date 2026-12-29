import type { ComponentProps, ReactNode } from "react";
import { useTranslation } from "react-i18next";

import { SelectionCheckbox } from "@/components/selection-checkbox";
import { cn } from "@/lib/utils";
import { Button, Icons } from "@wealthfolio/ui";
import { Card } from "@wealthfolio/ui/components/ui/card";

/** Turns selecting rows of a phone list on and off, from beside its search. */
export function PhoneSelectButton({
  active,
  disabled,
  onToggle,
}: {
  active: boolean;
  disabled: boolean;
  onToggle: () => void;
}) {
  const { t } = useTranslation();
  return (
    <Button
      variant={active ? "default" : "outline"}
      size="icon"
      className="size-9 shrink-0"
      disabled={disabled}
      onClick={onToggle}
      aria-pressed={active}
      aria-label={t("common:select")}
      title={t("common:select")}
    >
      <Icons.ListChecks className="h-4 w-4" aria-hidden="true" />
    </Button>
  );
}

/** An action of the bar below: its name under its icon, so that five fit side by side. */
export function PhoneSelectionAction({
  icon: Icon,
  label,
  className,
  ...props
}: { icon: typeof Icons.Tag; label: string } & Omit<ComponentProps<typeof Button>, "children">) {
  return (
    <Button
      variant="ghost"
      className={cn(
        "h-auto min-w-0 flex-1 flex-col justify-start gap-1 rounded-xl px-0.5! py-2 text-xs leading-tight font-medium whitespace-normal",
        className,
      )}
      {...props}
    >
      <Icon className="h-4.5 w-4.5" aria-hidden="true" />
      {label}
    </Button>
  );
}

/**
 * What can be done with the selected rows of a phone list. The bar stays above
 * the navigation for as long as rows can be selected: at the top of the list it
 * would be off screen once the list scrolls, and would push the rows down on the
 * first tap.
 */
export function PhoneSelectionBar({
  selectedCount,
  allSelected,
  onToggleSelectAll,
  onDone,
  readout,
  hint,
  children,
}: {
  selectedCount: number;
  /** Every loaded row is selected. */
  allSelected: boolean;
  onToggleSelectAll: () => void;
  /** Leaves selection. */
  onDone: () => void;
  /** Shown across from the count, such as what the rows add up to. */
  readout?: ReactNode;
  /** Why an action is unavailable for these rows. */
  hint?: string;
  /** The actions, Delete last. */
  children: ReactNode;
}) {
  const { t } = useTranslation();
  return (
    <Card
      role="region"
      aria-label={t("spending:transactions.bulkActions")}
      className="bg-card/95 sticky bottom-(--mobile-nav-total-offset) z-10 border p-2 shadow-lg backdrop-blur-md"
    >
      {/* Done is across from Delete, so that a slip cannot hit the other one. */}
      <div className="flex items-center gap-3 pe-2">
        <Button variant="ghost" size="sm" className="shrink-0 px-3" onClick={onDone}>
          {t("spending:filters.done")}
        </Button>
        <div className="flex min-w-0 flex-1 flex-wrap items-center justify-between gap-x-3 gap-y-1">
          <label className="flex cursor-pointer items-center gap-2 text-sm font-medium">
            <SelectionCheckbox
              checked={allSelected}
              indeterminate={!allSelected && selectedCount > 0}
              onCheckedChange={onToggleSelectAll}
              aria-label={allSelected ? t("common:deselect_all") : t("common:select_all")}
            />
            <span aria-live="polite">
              {selectedCount > 0
                ? t("spending:transactions.selectedCount", { count: selectedCount })
                : t("common:select_all")}
            </span>
          </label>
          {readout}
        </div>
      </div>
      <div className="flex items-stretch gap-1">{children}</div>
      {hint && <p className="text-muted-foreground px-3 pb-1 text-center text-xs">{hint}</p>}
    </Card>
  );
}
