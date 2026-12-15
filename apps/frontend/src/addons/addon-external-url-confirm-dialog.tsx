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
import { useEffect, useSyncExternalStore } from "react";
import { Trans, useTranslation } from "react-i18next";
import {
  getAddonExternalUrlConfirmation,
  mountAddonExternalUrlConfirmationDialog,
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

  // Requests are refused while the dialog is unmounted, as behind the profile
  // screens or after sign-out, and one left open is declined on unmount, so
  // none can appear once the user returns.
  useEffect(() => mountAddonExternalUrlConfirmationDialog(), []);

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
            {/* Separate <bdi> elements keep the addon name from changing how the
                destination reads in right-to-left text. The values are
                children, not interpolated, so a name cannot add markup. */}
            <Trans
              i18nKey="common:addon_open_external_desc"
              components={{
                addon: <bdi>{request?.addonName ?? ""}</bdi>,
                destination: <bdi>{request?.host ?? ""}</bdi>,
              }}
            />
            {/* One description, so the dialog keeps a single accessible description. */}
            {request?.returnsResult && <> {t("common:addon_redirect_flow_note")}</>}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>{t("common:cancel")}</AlertDialogCancel>
          {/* Opening from this click gives the web build the user gesture its
              popup blocker expects. */}
          <AlertDialogAction
            disabled={request?.preparing === true}
            onClick={() => settleAddonExternalUrlConfirmation(true)}
          >
            {t("common:addon_open_external_confirm")}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
