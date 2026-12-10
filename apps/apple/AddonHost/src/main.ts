// Entry of the native app's add-on host page. Everything that runs add-ons —
// discovery, the sandbox iframes, the permission guard and the host API — is
// the web app's own code, imported unchanged. This file only connects it to
// the app: it boots add-ons, reports their pages, and shows the one the app
// asks for.
import "./host.css";

import { installProfileSession } from "@/features/profiles/session";
import { LANGUAGE_STORAGE_KEY } from "@/i18n/i18n";
import { matchPath } from "react-router-dom";
import { emitFromNative } from "./shims/tauri-event";
import { notifyNative } from "./shims/native-channel";

const query = new URLSearchParams(window.location.search);

function applyAppearance(theme: string | null, language: string | null) {
  const root = document.documentElement;
  root.classList.toggle("dark", theme === "dark");
  root.classList.toggle("light", theme !== "dark");
  root.setAttribute("data-theme", "signature");
  if (language) {
    root.lang = language;
    root.dir = ["ar", "fa", "he", "ur"].includes(language.split("-")[0] ?? "") ? "rtl" : "ltr";
  }
}

// The app has one database and no profiles; it still admits one session so
// the host code's profile checks behave as they do on desktop.
installProfileSession({ profileId: "native", scopeId: crypto.randomUUID() });

const language = query.get("lang");
if (language) {
  try {
    localStorage.setItem(LANGUAGE_STORAGE_KEY, language);
  } catch {
    // Storage can be unavailable; i18n then falls back to English.
  }
}
applyAppearance(query.get("theme"), language);

const [
  { default: i18n },
  { loadAllAddons, reloadAllAddons },
  runtimeContext,
  { activationCoordinator },
  { addonIframeManager },
  externalUrl,
] = await Promise.all([
  import("@/i18n/i18n"),
  import("@/addons/addons-loader"),
  import("@/addons/addons-runtime-context"),
  import("@/addons/activation-coordinator"),
  import("@/addons/iframe/addon-iframe-manager"),
  import("@/addons/addon-external-url-confirm"),
]);

const container = document.getElementById("addon-route") as HTMLElement;
let shown: { addonId: string; routeId: string } | undefined;

// Add-on pages and their links, for the app's menu.
function publishPages() {
  notifyNative("pages", {
    items: runtimeContext.getDynamicNavItems().map(({ id, addonId, title, href, icon, order }) => ({
      id,
      addonId,
      title,
      href,
      icon: icon ?? null,
      order,
    })),
    routes: runtimeContext.getDynamicRoutes().map(({ addonId, routeId, href, title }) => ({
      addonId,
      routeId,
      href,
      title: title ?? null,
    })),
  });
}
runtimeContext.subscribeToNavigationUpdates(publishPages);

// An add-on asking to navigate: its own pages open here, the rest go to the app.
runtimeContext.setAddonNavigationHandler((route) => {
  if (!showRoute(route)) notifyNative("navigate", { route });
});

// Data changes made through the host API refresh the app's screens.
runtimeContext.setAddonQueryClient({
  invalidateQueries: ({ queryKey }) => notifyNative("invalidate", { queryKey }),
  refetchQueries: ({ queryKey }) => notifyNative("invalidate", { queryKey }),
});

// An add-on asking to open a web page: the app asks the user, as the web
// app's confirmation dialog does, and answers through wfHost.settleExternalUrl.
externalUrl.mountAddonExternalUrlConfirmationDialog();
externalUrl.subscribeAddonExternalUrlConfirmation(() => {
  const request = externalUrl.getAddonExternalUrlConfirmation();
  if (request) notifyNative("confirmExternalUrl", { ...request });
});

function hide() {
  if (shown) addonIframeManager.detachRoute(shown.addonId, container);
  shown = undefined;
}

function showRoute(href: string): boolean {
  const url = new URL(href, "https://host.invalid");
  for (const route of runtimeContext.getDynamicRoutes()) {
    const match = matchPath({ path: route.path, end: true }, url.pathname);
    if (!match) continue;
    void open(route.addonId, route.routeId, {
      hash: url.hash,
      params: match.params,
      pathname: url.pathname,
      search: url.search,
    });
    return true;
  }
  return false;
}

async function open(
  addonId: string,
  routeId: string,
  location: {
    hash: string;
    params: Record<string, string | undefined>;
    pathname: string;
    search: string;
  },
) {
  if (shown && (shown.addonId !== addonId || shown.routeId !== routeId)) hide();
  notifyNative("routeStatus", { addonId, status: "loading" });
  const activated = await activationCoordinator.activateView(addonId).catch(() => false);
  if (!activated) {
    notifyNative("routeStatus", {
      addonId,
      status: "error",
      message: i18n.t("common:addon_start_failed", { id: addonId }),
    });
    return;
  }
  if (!shown) {
    addonIframeManager.attachRoute(addonId, container);
    shown = { addonId, routeId };
  }
  addonIframeManager.updateRoute(addonId, routeId, location);
}

declare global {
  interface Window {
    wfHost: {
      show(href: string): boolean;
      hide(): void;
      reload(): Promise<void>;
      retry(): void;
      setAppearance(theme: string, language: string): void;
      emit(event: string, payload: unknown): void;
      settleExternalUrl(confirmed: boolean): void;
    };
  }
}

// Called by the app.
window.wfHost = {
  show: showRoute,
  hide,
  reload: async () => {
    hide();
    await reloadAllAddons();
    publishPages();
  },
  retry: () => {
    if (shown) addonIframeManager.retryRoute(shown.addonId);
  },
  setAppearance: (theme, nextLanguage) => {
    applyAppearance(theme, nextLanguage);
    void i18n.changeLanguage(nextLanguage);
  },
  emit: emitFromNative,
  settleExternalUrl: externalUrl.settleAddonExternalUrlConfirmation,
};

await loadAllAddons();
publishPages();
notifyNative("ready");
