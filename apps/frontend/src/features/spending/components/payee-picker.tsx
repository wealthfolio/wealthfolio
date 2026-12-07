import { useMemo, useState, type ReactElement } from "react";
import { useTranslation } from "react-i18next";

import {
  Button,
  Command,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
  FormRowLabel,
  Icons,
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@wealthfolio/ui";

import { useNameComparator } from "@/hooks/use-name-comparator";
import { cn } from "@/lib/utils";

import { usePayeeIndex, usePayees } from "../hooks/use-payees";
import { nameKey, sameName, searchKey } from "../lib/payee";
import type { PayeeSummary, PayeeValue } from "../types/payee";
import { PayeeAvatar } from "./payee-avatar";

/** More matches than this are found by typing more of the name. */
const MAX_LISTED = 100;
export const MAX_PAYEE_NAME_LENGTH = 200;

interface PayeeCommandProps {
  /** Gets the check mark. */
  selectedId?: string | null;
  /** Left out of the list. */
  excludedId?: string;
  onSelect: (payee: PayeeValue) => void;
  /** Offers to add a typed name that no payee has. */
  canCreate?: boolean;
  /** Offered to add before anything is typed: the name the bank text gives. */
  suggestedName?: string | null;
  /** Offers "No payee". */
  onClear?: () => void;
  /** Offers to find the payee again from rules and the imported name. */
  onResume?: () => void;
}

/** The searchable list of payees, for any popover. */
export function PayeeCommand({
  selectedId,
  excludedId,
  onSelect,
  canCreate = false,
  suggestedName,
  onClear,
  onResume,
}: PayeeCommandProps) {
  const { t } = useTranslation();
  const compareNames = useNameComparator();
  const { data: payees = [], isLoading } = usePayees();
  const [search, setSearch] = useState("");

  const sorted = useMemo(
    () => [...payees].sort((a, b) => compareNames(a.name, b.name)),
    [payees, compareNames],
  );
  const typed = search.trim();
  const needle = searchKey(search);
  const found = sorted.filter(
    (payee) => payee.id !== excludedId && searchKey(payee.name).includes(needle),
  );
  // Adding a name another payee has, as the backend compares them, gives that
  // payee.
  const exists = payees.some((payee) => sameName(payee.name, search));
  // A name of signs only is a name too, as the backend takes it.
  const showCreate = canCreate && !isLoading && nameKey(search) !== "" && !exists;
  // Before anything is typed, the payee the bank text names comes first, or
  // is offered to add. The backend gives the name as a payee that has it
  // writes it.
  const suggested = needle === "" ? suggestedName?.trim() : undefined;
  const suggestedPayee = suggested && found.find((payee) => payee.name === suggested);
  if (suggestedPayee) found.unshift(...found.splice(found.indexOf(suggestedPayee), 1));
  const showSuggested = canCreate && !isLoading && !!suggested && !suggestedPayee;
  const showClear = onClear && needle === "";
  const showResume = onResume && needle === "";

  return (
    <Command shouldFilter={false}>
      <CommandInput
        placeholder={t(
          canCreate
            ? "spending:payees.searchOrAddPlaceholder"
            : "spending:payees.searchPlaceholder",
        )}
        value={search}
        onValueChange={setSearch}
        maxLength={MAX_PAYEE_NAME_LENGTH}
      />
      <CommandList>
        {showSuggested && (
          <CommandGroup>
            <CommandItem
              value="__suggested__"
              onSelect={() => suggested && onSelect({ name: suggested })}
              className="flex items-center gap-2"
            >
              <Icons.Plus className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              <span dir="auto" className="min-w-0 truncate">
                {t("spending:payees.add", { name: suggested })}
              </span>
            </CommandItem>
          </CommandGroup>
        )}
        {found.length === 0 && !showCreate && (
          <p className="text-muted-foreground p-3 text-center text-xs">
            {t(
              needle
                ? "spending:payees.noMatch"
                : canCreate
                  ? "spending:payees.noneTypeToAdd"
                  : "spending:payees.none",
            )}
          </p>
        )}
        {found.length > 0 && (
          <CommandGroup>
            {found.slice(0, MAX_LISTED).map((payee) => (
              <CommandItem
                key={payee.id}
                value={payee.id}
                onSelect={() => onSelect({ id: payee.id })}
                className="flex items-center gap-2"
              >
                <PayeeAvatar payee={payee} />
                <span dir="auto" className="min-w-0 flex-1 truncate rtl:text-right">
                  {payee.name}
                </span>
                {payee.id === selectedId && (
                  <Icons.Check className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                )}
              </CommandItem>
            ))}
          </CommandGroup>
        )}
        {(showCreate || showClear || showResume) && (
          <>
            <CommandSeparator />
            <CommandGroup>
              {showCreate && (
                <CommandItem
                  value="__create__"
                  onSelect={() => onSelect({ name: typed })}
                  className="flex items-center gap-2"
                >
                  <Icons.Plus className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                  <span className="min-w-0 truncate">
                    {t("spending:payees.add", { name: typed })}
                  </span>
                </CommandItem>
              )}
              {showClear && (
                <CommandItem
                  value="__clear__"
                  onSelect={onClear}
                  className="flex items-center gap-2"
                >
                  <Icons.X className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                  {t("spending:payees.clear")}
                </CommandItem>
              )}
              {showResume && (
                <CommandItem
                  value="__resume__"
                  onSelect={onResume}
                  className="flex items-center gap-2"
                >
                  <Icons.Refresh className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                  {t("spending:payees.resume")}
                </CommandItem>
              )}
            </CommandGroup>
          </>
        )}
      </CommandList>
    </Command>
  );
}

/** The list in a popover that closes on a choice. */
export function PayeePopover({
  trigger,
  onSelect,
  onClear,
  onResume,
  ...command
}: PayeeCommandProps & { trigger: ReactElement }) {
  const [open, setOpen] = useState(false);
  const closing = <Args extends unknown[]>(action: (...args: Args) => void) => {
    return (...args: Args) => {
      setOpen(false);
      action(...args);
    };
  };
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger render={trigger} />
      <PopoverContent className="w-70 p-0" align="start">
        <PayeeCommand
          {...command}
          onSelect={closing(onSelect)}
          onClear={onClear && closing(onClear)}
          onResume={onResume && closing(onResume)}
        />
      </PopoverContent>
    </Popover>
  );
}

interface ActivityPayeeButtonProps {
  payee?: PayeeSummary | null;
  /** The name the bank text gives, offered while there is no payee. */
  suggestedName?: string | null;
  onSet: (payee: PayeeValue | null) => void;
  /** Offered only when the user set or cleared the payee by hand. */
  onResume?: () => void;
  className?: string;
  avatarClassName?: string;
  /** Classes of the icon that stands in for an unset payee. */
  emptyClassName?: string;
}

/** A transaction's payee in a list, which opens the list to change it. */
export function ActivityPayeeButton({
  payee,
  suggestedName,
  onSet,
  onResume,
  className,
  avatarClassName,
  emptyClassName,
}: ActivityPayeeButtonProps) {
  const { t } = useTranslation();
  return (
    <PayeePopover
      selectedId={payee?.id}
      canCreate
      suggestedName={suggestedName}
      onSelect={onSet}
      onClear={() => onSet(null)}
      onResume={onResume}
      trigger={
        <button
          type="button"
          aria-label={
            payee ? t("spending:payees.change", { name: payee.name }) : t("spending:payees.set")
          }
          className={cn(
            "hover:bg-muted/60 inline-flex min-w-0 items-center gap-1.5 rounded-md transition-colors",
            className,
            !payee && emptyClassName,
          )}
        >
          {payee ? (
            <>
              <PayeeAvatar payee={payee} className={avatarClassName} />
              <span dir="auto" className="truncate">
                {payee.name}
              </span>
            </>
          ) : (
            <Icons.Store className="text-muted-foreground h-3.5 w-3.5" aria-hidden="true" />
          )}
        </button>
      }
    />
  );
}

interface PayeeFieldProps {
  value: PayeeValue | null;
  onChange: (value: PayeeValue | null) => void;
  /** Left out of the list. */
  excludedId?: string;
  canCreate?: boolean;
  /** The name the bank text gives, offered while nothing is typed. */
  suggestedName?: string | null;
  /** Offers "No payee". By default once there is a payee. */
  canClear?: boolean;
  onResume?: () => void;
  /** Shown while there is no payee. */
  placeholder?: string;
  /** Shows the field as a row of a phone form, with its label inside. */
  rowLabel?: string;
  id?: string;
  className?: string;
  "aria-labelledby"?: string;
  "aria-describedby"?: string;
  "aria-invalid"?: boolean;
}

/** A form field that holds a payee. A new name is created by whoever saves. */
export function PayeeField({
  value,
  onChange,
  excludedId,
  canCreate,
  suggestedName,
  canClear = !!value,
  onResume,
  placeholder,
  rowLabel,
  className,
  ...control
}: PayeeFieldProps) {
  const { t } = useTranslation();
  const index = usePayeeIndex();
  const id = value && "id" in value ? value.id : null;
  const payee = id ? index?.get(id) : undefined;
  const name = value && "name" in value ? value.name : payee?.name;
  const missing = id !== null && index !== undefined && !payee;

  return (
    <PayeePopover
      selectedId={payee?.id}
      excludedId={excludedId}
      canCreate={canCreate}
      suggestedName={suggestedName}
      onSelect={onChange}
      onClear={canClear ? () => onChange(null) : undefined}
      onResume={onResume}
      trigger={
        <Button
          type="button"
          variant="field"
          className={cn("w-full justify-between", className)}
          {...control}
        >
          {rowLabel && <FormRowLabel>{rowLabel}</FormRowLabel>}
          <span className={cn("flex min-w-0 items-center gap-2", rowLabel && "ms-auto")}>
            {payee && <PayeeAvatar payee={payee} className="size-5" />}
            <span
              dir="auto"
              className={cn(
                "min-w-0 truncate",
                (!name || rowLabel) && "text-muted-foreground",
                missing && "text-destructive",
              )}
            >
              {name ??
                (missing
                  ? t("spending:payees.missing")
                  : (placeholder ??
                    t(rowLabel ? "spending:cashForm.none" : "spending:payees.select")))}
            </span>
          </span>
          <Icons.ChevronDown className="ms-2 h-4 w-4 shrink-0 opacity-50" aria-hidden="true" />
        </Button>
      }
    />
  );
}
