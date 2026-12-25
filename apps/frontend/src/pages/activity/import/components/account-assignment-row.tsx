import { AccountSelector } from "@/components/account-selector";
import { useIsMobileViewport } from "@/hooks/use-platform";
import type { Account } from "@/lib/types";
import type { ReactNode } from "react";
import { PhoneAccountField, PhoneAccountPicker } from "./phone-account-picker";

interface AccountAssignmentRowProps {
  /** The account reference as the file writes it, or what stands in for it. */
  reference: ReactNode;
  /** Names what the account is picked for, on the phone sheet. */
  description?: string;
  detail?: string;
  account?: Account | null;
  onSelect: (account: Account) => void;
  /** Other choices for these rows, after the account. */
  children?: ReactNode;
}

/** One of a file's accounts, and the account its rows are imported into. */
export function AccountAssignmentRow({
  reference,
  description,
  detail,
  account,
  onSelect,
  children,
}: AccountAssignmentRowProps) {
  const isPhone = useIsMobileViewport();
  return (
    <li
      className="flex flex-wrap items-center gap-3 px-4 py-2"
      data-testid="account-assignment-row"
    >
      <div className="min-w-0 flex-1">
        <div className="truncate text-sm">{reference}</div>
        {detail ? <p className="text-muted-foreground text-xs">{detail}</p> : null}
      </div>
      {isPhone ? (
        <div className="w-full">
          <PhoneAccountPicker
            selectedAccountId={account?.id}
            onSelect={onSelect}
            description={description}
            trigger={<PhoneAccountField account={account} />}
          />
        </div>
      ) : (
        <div className="min-w-45">
          <AccountSelector selectedAccount={account} setSelectedAccount={onSelect} variant="form" />
        </div>
      )}
      {children}
    </li>
  );
}
