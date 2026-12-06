import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@wealthfolio/ui";
import { useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import {
  getAddonExternalUrlConfirmation,
  settleAddonExternalUrlConfirmation,
  subscribeAddonExternalUrlConfirmation,
} from "./addon-external-url-confirm";

/** Asks the user before an addon opens a page in the browser. */
export function AddonExternalUrlConfirmDialog() {
  const { t } = useTranslation();
  const request = useSyncExternalStore(
    subscribeAddonExternalUrlConfirmation,
    getAddonExternalUrlConfirmation,
  );

  return (
    <AlertDialog
      open={request !== null}
      onOpenChange={(open) => {
        if (!open) {
          settleAddonExternalUrlConfirmation(false);
        }
      }}
    >
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{t("common:addon_open_external_title")}</AlertDialogTitle>
          <AlertDialogDescription>
            {t("common:addon_open_external_desc", {
              addonName: request?.addonName ?? "",
              host: request?.host ?? "",
            })}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>{t("common:cancel")}</AlertDialogCancel>
          {/* Opening from this click gives the web build the user gesture its
              popup blocker expects. */}
          <AlertDialogAction onClick={() => settleAddonExternalUrlConfirmation(true)}>
            {t("common:addon_open_external_confirm")}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
