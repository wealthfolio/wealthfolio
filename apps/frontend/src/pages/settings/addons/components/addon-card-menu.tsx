import { Button, Icons, Spinner } from "@wealthfolio/ui";
import {
  AlertDialog,
  AlertDialogAction,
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
import { useState } from "react";
import { Trans, useTranslation } from "react-i18next";

interface AddonCardMenuProps {
  addonName: string;
  isRemoving: boolean;
  isPinned: boolean;
  onViewPermissions: () => void;
  onRate: () => void;
  /** Absent when the add-on has no page to pin. */
  onTogglePin?: () => void;
  onRemove: () => void;
}

/** The card's secondary actions on phones, where its row of buttons doesn't fit. */
export function AddonCardMenu({
  addonName,
  isRemoving,
  isPinned,
  onViewPermissions,
  onRate,
  onTogglePin,
  onRemove,
}: AddonCardMenuProps) {
  const { t } = useTranslation();
  const [confirmOpen, setConfirmOpen] = useState(false);

  return (
    <>
      <DropdownMenu>
        <DropdownMenuTrigger
          render={
            <Button
              variant="ghost"
              size="icon"
              disabled={isRemoving}
              className="text-muted-foreground h-9 w-9 p-0 sm:hidden"
              aria-label={t("settings:institutions.actions", { name: addonName })}
            />
          }
        >
          {isRemoving ? (
            <Spinner className="h-4 w-4" />
          ) : (
            <Icons.MoreVertical className="h-4 w-4" aria-hidden="true" />
          )}
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="w-56">
          <DropdownMenuItem onClick={onViewPermissions}>
            <Icons.Eye />
            {t("settings:addons_view_permissions")}
          </DropdownMenuItem>
          <DropdownMenuItem onClick={onRate}>
            <Icons.Star />
            {t("settings:addons_rate_addon")}
          </DropdownMenuItem>
          {onTogglePin && (
            <DropdownMenuItem onClick={onTogglePin}>
              {isPinned ? <Icons.PinOff /> : <Icons.Pin />}
              {isPinned ? t("settings:addons_unpin_tooltip") : t("settings:addons_pin_tooltip")}
            </DropdownMenuItem>
          )}
          <DropdownMenuSeparator />
          <DropdownMenuItem variant="destructive" onClick={() => setConfirmOpen(true)}>
            <Icons.Trash />
            {t("settings:addons_remove_addon")}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>

      <AlertDialog open={confirmOpen} onOpenChange={setConfirmOpen}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t("settings:addons_remove_confirm_title")}</AlertDialogTitle>
            <AlertDialogDescription>
              <Trans
                i18nKey="settings:addons_remove_confirm_message"
                values={{ name: addonName }}
                components={{ strong: <strong /> }}
              />{" "}
              {t("settings:addons_remove_confirm_description")}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t("common:cancel")}</AlertDialogCancel>
            <AlertDialogAction variant="destructive" onClick={onRemove}>
              {t("common:delete")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}
