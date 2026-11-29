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

export interface AccountOperationsProps {
  account: Account;
  /** Opens the upload dialog for the account's logo or its platform's. */
  onChangeImage?: (owner: "account" | "platform") => void;
  /** Whether the account belongs to a platform whose logo can be set. */
  hasPlatform?: boolean;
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
  onChangeImage,
  hasPlatform = false,
}: AccountOperationsProps) {
  const { t } = useTranslation();
  const [showDeleteAlert, setShowDeleteAlert] = useState(false);
  const [showArchiveAlert, setShowArchiveAlert] = useState(false);

  const handleDelete = () => {
    onDelete(account);
    setShowDeleteAlert(false);
  };

  const handleArchive = () => {
    onArchive(account, true);
    setShowArchiveAlert(false);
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
          {onChangeImage && (
            <>
              <DropdownMenuSeparator />
              <DropdownMenuItem onClick={() => onChangeImage("account")}>
                <Icons.ImageUp className="me-2 h-4 w-4" />
                {t("common:image.title_account")}
              </DropdownMenuItem>
              {hasPlatform && (
                <DropdownMenuItem onClick={() => onChangeImage("platform")}>
                  <Icons.ImageUp className="me-2 h-4 w-4" />
                  {t("common:image.title_platform")}
                </DropdownMenuItem>
              )}
            </>
          )}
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

      {/* Archive Confirmation Dialog */}
      <AlertDialog open={showArchiveAlert} onOpenChange={setShowArchiveAlert}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle className="flex items-center gap-2">
              <Icons.AlertTriangle className="text-warning h-5 w-5" />
              {t("settings:accounts.archive_title")}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {t("settings:accounts.archive_description")}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t("common:cancel")}</AlertDialogCancel>
            <Button onClick={handleArchive}>{t("settings:accounts.operations_archive")}</Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}
