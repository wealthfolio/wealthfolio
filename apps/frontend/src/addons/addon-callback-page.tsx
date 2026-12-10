import { postAddonRedirectCallback } from "@/adapters";
import { Spinner } from "@wealthfolio/ui";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { ADDON_CALLBACK_PAGE_PATH } from "./addon-redirect-flow";

// The addon id rules of `validate_addon_id`; the server checks them again.
const CALLBACK_PATH_PATTERN = new RegExp(
  `^${ADDON_CALLBACK_PAGE_PATH}/([a-z0-9][a-z0-9._-]{0,63})/?$`,
);

type Delivery = "sending" | "delivered" | "refused";

export function isAddonCallbackPage(pathname: string): boolean {
  return CALLBACK_PATH_PATTERN.test(pathname);
}

let delivery: Promise<boolean> | undefined;

/**
 * Reads the provider's query string once, removes it from the address bar and
 * the tab history, then posts it to the server, which hands it to the tab
 * where the addon waits. Shared across renders, so React's development double
 * effects post it only once.
 */
function deliverOnce(): Promise<boolean> {
  if (!delivery) {
    const { pathname, search } = window.location;
    window.history.replaceState(null, "", pathname);
    const addonId = CALLBACK_PATH_PATTERN.exec(pathname)?.[1];
    delivery =
      addonId && search.length > 1
        ? postAddonRedirectCallback(addonId, search.slice(1)).catch(() => false)
        : Promise.resolve(false);
  }
  return delivery;
}

/**
 * Page a sign-in provider sends the user back to, in a new tab, on the web
 * build (`navigation.startRedirectFlow`). It renders outside the profile shell:
 * it loads no profile and no addon, and shows no financial data. It never
 * says why a callback was refused.
 */
export function AddonCallbackPage() {
  const { t } = useTranslation();
  const [status, setStatus] = useState<Delivery>("sending");

  useEffect(() => {
    let current = true;
    void deliverOnce().then((delivered) => {
      if (current) {
        setStatus(delivered ? "delivered" : "refused");
      }
    });
    return () => {
      current = false;
    };
  }, []);

  return (
    <main className="bg-background text-foreground flex min-h-screen flex-col items-center justify-center p-6">
      <div className="flex max-w-md flex-col items-center gap-3 text-center" aria-live="polite">
        {status === "sending" ? (
          <>
            <Spinner className="text-muted-foreground h-8 w-8" />
            <p className="text-muted-foreground text-sm">{t("common:addon_callback_sending")}</p>
          </>
        ) : (
          <>
            <h1 className="text-lg font-semibold">
              {status === "delivered"
                ? t("common:addon_callback_done_title")
                : t("common:addon_callback_refused_title")}
            </h1>
            <p className="text-muted-foreground text-sm">
              {status === "delivered"
                ? t("common:addon_callback_done_desc")
                : t("common:addon_callback_refused_desc")}
            </p>
          </>
        )}
      </div>
    </main>
  );
}
