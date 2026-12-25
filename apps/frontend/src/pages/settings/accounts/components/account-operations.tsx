import { useState } from "react";
import { useTranslation } from "react-i18next";

import { Button } from "@wealthfolio/ui/components/ui/button";
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@wealthfolio/ui/components/ui/alert-dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@wealthfolio/ui/components/ui/dropdown-menu";
import { Icons } from "@wealthfolio/ui/components/ui/icons";

import type { Account } from "@/lib/types";
import { ArchiveAccountDialog } from "./archive-account-dialog";

export interface AccountOperationsProps {
  account: Account;
  onEdit: (account: Account) => void | undefined;
  onDelete: (account: Account) => void | undefined;
  onArchive: (account: Account, archive: boolean) => void | undefined;
  onHide: (account: Account, hide: boolean) => void | undefined;
}

export function AccountOperations({
  account,
  onEdit,
  onDelete,
  onArchive,
  onHide,
}: AccountOperationsProps) {
  const { t } = useTranslation();
  const [showDeleteAlert, setShowDeleteAlert] = useState(false);
  const [showArchiveAlert, setShowArchiveAlert] = useState(false);

  const handleDelete = () => {
    onDelete(account);
    setShowDeleteAlert(false);
  };

  const handleRestore = () => {
    onArchive(account, false);
  };

  return (
    <>
      <DropdownMenu>
        {/* Named by aria-label, not an sr-only span: the span is positioned against the
            settings shell, not the page that scrolls, so a long list stretched the shell
            and gave it a second scrollbar (#2252). */}
        <DropdownMenuTrigger
          render={<Button variant="ghost" size="icon-xs" />}
          aria-label={t("settings:accounts_operations_open")}
        >
          <Icons.MoreVertical className="h-4 w-4" />
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end">
          <DropdownMenuItem onClick={() => onEdit(account)}>
            {t("settings:accounts_operations_edit")}
          </DropdownMenuItem>
          <DropdownMenuItem onClick={() => onHide(account, account.isActive)}>
            {account.isActive
              ? t("settings:accounts.operations_hide")
              : t("settings:accounts.operations_show")}
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          {account.isArchived ? (
            <DropdownMenuItem onClick={handleRestore}>
              {t("settings:accounts.operations_restore")}
            </DropdownMenuItem>
          ) : (
            <DropdownMenuItem onClick={() => setShowArchiveAlert(true)}>
              {t("settings:accounts.operations_archive")}
            </DropdownMenuItem>
          )}
          <DropdownMenuItem
            className="text-destructive focus:text-destructive flex cursor-pointer items-center"
            onClick={() => setShowDeleteAlert(true)}
          >
            {t("common:delete")}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      {/* Delete Confirmation Dialog */}
      <AlertDialog open={showDeleteAlert} onOpenChange={setShowDeleteAlert}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t("settings:accounts_delete_title")}</AlertDialogTitle>
            <AlertDialogDescription>
              {account.providerAccountId
                ? t("settings:accounts_broker_delete_description")
                : t("settings:accounts_delete_description")}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t("common:cancel")}</AlertDialogCancel>
            <Button variant="destructive" onClick={handleDelete}>
              <Icons.Trash className="me-2 h-4 w-4" />
              <span>{t("common:delete")}</span>
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      <ArchiveAccountDialog
        open={showArchiveAlert}
        onOpenChange={setShowArchiveAlert}
        onConfirm={() => onArchive(account, true)}
      />
    </>
  );
}
