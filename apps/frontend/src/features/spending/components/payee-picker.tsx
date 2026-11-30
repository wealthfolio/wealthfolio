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
  Icons,
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@wealthfolio/ui";

import { useNameComparator } from "@/hooks/use-name-comparator";
import { cn } from "@/lib/utils";

import { usePayeeIndex, usePayees } from "../hooks/use-payees";
import { normalizePayeeName } from "../lib/payee";
import type { PayeeValue } from "../types/payee";
import { PayeeAvatar } from "./payee-avatar";

/** More matches than this are found by typing more of the name. */
const MAX_LISTED = 100;
const MAX_NAME_LENGTH = 200;

interface PayeeCommandProps {
  /** Gets the check mark. */
  selectedId?: string | null;
  onSelect: (payee: PayeeValue) => void;
  /** Offers to add a typed name that no payee has. */
  canCreate?: boolean;
  /** Offers "No payee". */
  onClear?: () => void;
  /** Offers to find the payee again from rules and the imported name. */
  onResume?: () => void;
}

/** The searchable list of payees, for any popover. */
export function PayeeCommand({
  selectedId,
  onSelect,
  canCreate = false,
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
  const needle = normalizePayeeName(search);
  const found = sorted.filter((payee) => normalizePayeeName(payee.name).includes(needle));
  const exists = payees.some((payee) => normalizePayeeName(payee.name) === needle);
  const showCreate = canCreate && !isLoading && needle !== "" && !exists;
  const showClear = onClear && needle === "";
  const showResume = onResume && needle === "";

  return (
    <Command shouldFilter={false}>
      <CommandInput
        placeholder={t("spending:payees.searchPlaceholder")}
        value={search}
        onValueChange={setSearch}
        maxLength={MAX_NAME_LENGTH}
      />
      <CommandList>
        {found.length === 0 && !showCreate && (
          <p className="text-muted-foreground p-3 text-center text-xs">
            {t(needle ? "spending:payees.noMatch" : "spending:payees.none")}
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
                <span className="min-w-0 flex-1 truncate">{payee.name}</span>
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

interface PayeeFieldProps {
  value: PayeeValue | null;
  onChange: (value: PayeeValue | null) => void;
  canCreate?: boolean;
  /** A field that needs a payee has no "No payee". */
  required?: boolean;
  onResume?: () => void;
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
  canCreate,
  required = false,
  onResume,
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
      canCreate={canCreate}
      onSelect={onChange}
      onClear={value && !required ? () => onChange(null) : undefined}
      onResume={onResume}
      trigger={
        <Button
          type="button"
          variant="field"
          className={cn("w-full justify-between", className)}
          {...control}
        >
          <span className="flex min-w-0 items-center gap-2">
            {payee && <PayeeAvatar payee={payee} className="size-5" />}
            <span
              className={cn(
                "min-w-0 truncate",
                !name && "text-muted-foreground",
                missing && "text-destructive",
              )}
            >
              {name ?? t(missing ? "spending:payees.missing" : "spending:payees.select")}
            </span>
          </span>
          <Icons.ChevronDown className="ms-2 h-4 w-4 shrink-0 opacity-50" aria-hidden="true" />
        </Button>
      }
    />
  );
}
