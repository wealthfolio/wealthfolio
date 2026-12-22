import { Button } from "@wealthfolio/ui/components/ui/button";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Popover, PopoverContent, PopoverTrigger } from "@wealthfolio/ui/components/ui/popover";
import { Switch } from "@wealthfolio/ui/components/ui/switch";
import { useId, type ReactElement, type ReactNode } from "react";
import { useTranslation } from "react-i18next";

import { cn } from "@/lib/utils";

const rowClassName =
  "hover:bg-accent flex w-full items-center justify-between gap-3 rounded-xl px-3 py-3 text-start text-sm font-medium md:py-2 transition-colors";

/** The button and popover that hold a list's view options. */
export function ViewMenu({
  label,
  disabled,
  open,
  onOpenChange,
  trigger,
  children,
}: {
  label: string;
  disabled?: boolean;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  /** The button, icon included, where the default one does not match its neighbours. */
  trigger?: ReactElement;
  children: ReactNode;
}) {
  return (
    // Modal, so the tap or click that closes the menu does nothing else.
    <Popover open={open} onOpenChange={onOpenChange} modal>
      <PopoverTrigger
        aria-label={label}
        disabled={disabled}
        render={
          trigger ?? (
            <Button
              variant="ghost"
              size="sm"
              className="text-muted-foreground hover:bg-success-subtle h-8 w-8 p-0"
            >
              <Icons.ListFilter className="h-4 w-4" />
            </Button>
          )
        }
      />
      <PopoverContent
        align="end"
        className="border-border/50 bg-card min-w-50 rounded-2xl border p-2 shadow-lg backdrop-blur-xl"
      >
        {children}
      </PopoverContent>
    </Popover>
  );
}

/** A titled part of the menu. */
export function ViewMenuGroup({ title, children }: { title: string; children: ReactNode }) {
  const titleId = useId();
  return (
    <div role="group" aria-labelledby={titleId}>
      <p
        id={titleId}
        className="text-muted-foreground px-2 py-1.5 text-xs font-medium tracking-wider uppercase"
      >
        {title}
      </p>
      {children}
    </div>
  );
}

/** A titled set of options, one of which is selected. */
export function ViewMenuOptions<T extends string>({
  title,
  options,
  value,
  onChange,
}: {
  title: string;
  options: { value: T; label: string }[];
  value: T;
  onChange: (value: T) => void;
}) {
  return (
    <ViewMenuGroup title={title}>
      {options.map((option) => {
        const selected = option.value === value;
        return (
          <button
            key={option.value}
            type="button"
            aria-pressed={selected}
            className={rowClassName}
            onClick={() => onChange(option.value)}
          >
            {option.label}
            <span
              className={cn(
                "flex h-4 w-4 shrink-0 items-center justify-center rounded-full border-2",
                selected ? "border-primary bg-primary" : "border-muted-foreground",
              )}
            >
              {selected && <span className="bg-primary-foreground h-1.5 w-1.5 rounded-full" />}
            </span>
          </button>
        );
      })}
    </ViewMenuGroup>
  );
}

/** A row that turns something on or off. */
export function ViewMenuSwitch({
  label,
  checked,
  onChange,
}: {
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <label className={cn(rowClassName, "cursor-pointer")}>
      {label}
      <Switch size="sm" checked={checked} onCheckedChange={(next) => onChange(next)} />
    </label>
  );
}

/** A row that does something instead of selecting an option. */
export function ViewMenuAction({ label, onClick }: { label: string; onClick: () => void }) {
  return (
    <button type="button" className={rowClassName} onClick={onClick}>
      {label}
    </button>
  );
}

export function ViewMenuSeparator() {
  return <div className="bg-border/70 mx-2 my-1.5 h-px" />;
}

/** Something a list's rows can show or leave out. */
export interface ListDisplayOption {
  id: string;
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}

/**
 * The menu beside a phone list's filter button: how its rows look, where the
 * filter sheet holds which rows are listed.
 */
export function ListDisplayMenu({
  options,
  children,
}: {
  options: ListDisplayOption[];
  /** Options of the list's own, shown first. */
  children?: ReactNode;
}) {
  const { t } = useTranslation();
  return (
    <ViewMenu
      label={t("holdings:display_options")}
      trigger={
        <Button variant="outline" size="icon" className="size-9 flex-shrink-0">
          <Icons.Settings2 className="h-4 w-4" />
        </Button>
      }
    >
      {children}
      {children && options.length > 0 && <ViewMenuSeparator />}
      {options.length > 0 && (
        <ViewMenuGroup title={t("dashboard:holdings.filter_display")}>
          {options.map((option) => (
            <ViewMenuSwitch
              key={option.id}
              label={option.label}
              checked={option.checked}
              onChange={option.onChange}
            />
          ))}
        </ViewMenuGroup>
      )}
    </ViewMenu>
  );
}
