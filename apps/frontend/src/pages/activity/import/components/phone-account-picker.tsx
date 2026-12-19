import { AccountTypeIconTile } from "@/components/account-type-icon";
import { accountTypeGroupLabel } from "@/components/account-type-group-label";
import { useAccounts } from "@/hooks/use-accounts";
import type { Account } from "@/lib/types";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { ScrollArea } from "@wealthfolio/ui/components/ui/scroll-area";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
  SheetTrigger,
} from "@wealthfolio/ui/components/ui/sheet";
import { cn } from "@/lib/utils";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { useMemo, useState, type ComponentProps, type ReactElement } from "react";
import { useTranslation } from "react-i18next";

interface PhoneAccountFieldProps extends ComponentProps<typeof Button> {
  account?: Account | null;
}

/** A full-width field showing the picked account, to open a PhoneAccountPicker. */
export function PhoneAccountField({ account, className, ...props }: PhoneAccountFieldProps) {
  const { t } = useTranslation();
  return (
    <Button
      type="button"
      variant="field"
      className={cn("w-full justify-between font-normal", className)}
      {...props}
    >
      {account ? (
        <span className="flex min-w-0 items-center gap-2">
          <AccountTypeIconTile accountType={account.accountType} />
          <span dir="auto" className="truncate rtl:text-right">
            {account.name}
          </span>
        </span>
      ) : (
        <span className="text-muted-foreground truncate">
          {t("common:component.select_an_account")}
        </span>
      )}
      <Icons.ChevronDown className="h-4 w-4 shrink-0 opacity-50" aria-hidden="true" />
    </Button>
  );
}

interface PhoneAccountPickerProps {
  selectedAccountId?: string | null;
  onSelect: (account: Account) => void;
  /** The element that opens the sheet, such as a form row or a field button. */
  trigger: ReactElement;
  /** What the account is picked for, such as the statement account being assigned. */
  description?: string;
}

/**
 * Picks an account on a phone: a bottom sheet listing the accounts the desktop
 * AccountSelector offers (active, not archived), by type, in 48px rows.
 */
export function PhoneAccountPicker({
  selectedAccountId,
  onSelect,
  trigger,
  description,
}: PhoneAccountPickerProps) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const { accounts } = useAccounts({ filterActive: true, includeArchived: false });

  const groups = useMemo(() => {
    const byType = new Map<string, Account[]>();
    for (const account of accounts) {
      byType.set(account.accountType, [...(byType.get(account.accountType) ?? []), account]);
    }
    return [...byType];
  }, [accounts]);

  return (
    <Sheet open={open} onOpenChange={setOpen}>
      <SheetTrigger render={trigger} />
      <SheetContent side="bottom" className="mx-1 flex h-[80vh] flex-col rounded-t-4xl p-0">
        <SheetHeader className="border-border border-b px-6 py-4">
          <SheetTitle>{t("common:component.select_account")}</SheetTitle>
          {description ? (
            <SheetDescription className="truncate font-mono">{description}</SheetDescription>
          ) : null}
        </SheetHeader>
        <ScrollArea className="min-h-0 flex-1 px-4 py-4">
          {accounts.length === 0 ? (
            <p className="text-muted-foreground py-6 text-center text-sm">
              {t("common:component.no_accounts_found")}
            </p>
          ) : (
            <div className="space-y-6">
              {groups.map(([type, accountsInGroup]) => (
                <div key={type} role="group" aria-label={accountTypeGroupLabel(type, t)}>
                  <h3 className="text-muted-foreground mb-1 px-3 text-xs font-medium">
                    {accountTypeGroupLabel(type, t)}
                  </h3>
                  {accountsInGroup.map((account) => {
                    const selected = account.id === selectedAccountId;
                    return (
                      <button
                        key={account.id}
                        type="button"
                        aria-pressed={selected}
                        onClick={() => {
                          onSelect(account);
                          setOpen(false);
                        }}
                        className="hover:bg-accent active:bg-accent/80 focus-visible:border-primary flex min-h-12 w-full items-center gap-3 rounded-lg border border-transparent px-3 py-2 text-start text-base transition-colors focus:outline-none"
                      >
                        <AccountTypeIconTile
                          accountType={account.accountType}
                          className="size-8 rounded-lg [&_svg]:size-4"
                        />
                        <span
                          dir="auto"
                          className="text-foreground min-w-0 flex-1 truncate rtl:text-right"
                        >
                          {account.name}
                        </span>
                        <span className="text-muted-foreground shrink-0 text-sm">
                          {account.currency}
                        </span>
                        <Icons.Check
                          aria-hidden="true"
                          className={
                            selected
                              ? "text-muted-foreground size-4 shrink-0"
                              : "size-4 shrink-0 opacity-0"
                          }
                        />
                      </button>
                    );
                  })}
                </div>
              ))}
            </div>
          )}
        </ScrollArea>
      </SheetContent>
    </Sheet>
  );
}
