import { Dialog, DialogContent } from "@wealthfolio/ui/components/ui/dialog";
import { useIsMobileViewport } from "@/hooks/use-platform";
import { useSettingsContext } from "@/lib/settings-provider";
import type { Account } from "@/lib/types";
import { AccountForm } from "./account-form";

export interface AccountEditModalProps {
  account?: Account;
  open?: boolean;
  onClose?: () => void;
  /** Called after closing, with the account as saved. */
  onSaved?: (account: Account) => void;
}

export function AccountEditModal({ account, open, onClose, onSaved }: AccountEditModalProps) {
  const { settings } = useSettingsContext();

  const defaultValues = {
    id: account?.id ?? undefined,
    name: account?.name ?? "",
    accountType: (account?.accountType ?? "SECURITIES") as
      | "SECURITIES"
      | "CASH"
      | "CREDIT_CARD"
      | "CRYPTOCURRENCY",
    group: account?.group ?? undefined,
    accountNumber: account?.accountNumber ?? "",
    platformId: account?.platformId ?? null,
    currency: account?.currency ?? settings?.baseCurrency ?? "USD",
    isDefault: account?.isDefault ?? false,
    isActive: account?.id ? account?.isActive : true,
    isArchived: account?.isArchived ?? false,
    trackingMode: account?.trackingMode,
    meta: account?.meta,
  };

  return (
    <Dialog open={open} onOpenChange={onClose} useIsMobile={useIsMobileViewport}>
      <DialogContent
        data-testid="account-modal"
        className="overflow-y-auto p-0 [--overlay-max-height:90vh] sm:max-w-230"
      >
        <AccountForm
          defaultValues={defaultValues}
          isSynced={!!account?.providerAccountId}
          onSuccess={(saved) => {
            onClose?.();
            if (saved) onSaved?.(saved);
          }}
        />
      </DialogContent>
    </Dialog>
  );
}
