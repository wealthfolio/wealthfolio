import { StartupScreen } from "@/components/startup-screen";
import { useProfile } from "@/features/profiles/profile-context";
import { Button } from "@wealthfolio/ui";
import { useTranslation } from "react-i18next";
import { isTauri, logger } from "@/adapters";
import { setAddonLocalizationSnapshot } from "@/addons/iframe/addon-sandbox-localization";
import { createContext, ReactNode, useContext, useEffect, useState } from "react";

import { getPlatform } from "@/hooks/use-platform";
import { useSettings } from "@/hooks/use-settings";
import { useSettingsMutation } from "@/hooks/use-settings-mutation";
import { setLanguageDirection, useDocumentDirection } from "@/i18n/direction";
import i18n, { LANGUAGE_STORAGE_KEY } from "@/i18n/i18n";
import { DEFAULT_LOCALE } from "@/i18n/locales";
import { Settings, SettingsContextType } from "@/lib/types";
import { isGainColors, resolveGainColors } from "@/themes/gain-colors";
import {
  isTextSize,
  measureDynamicTypeScale,
  resolveTextSize,
  setSystemTextScale,
  TEXT_SIZE_STORAGE_KEY,
} from "@/themes/text-size";
import { isThemeId, resolveThemeId } from "@/themes/themes";
import { FormattingProvider, resolveFormattingLocale } from "@wealthfolio/ui";

interface ExtendedSettingsContextType extends SettingsContextType {
  updateSettings: (
    updates: Partial<
      Pick<
        Settings,
        | "themeId"
        | "gainColors"
        | "theme"
        | "font"
        | "textSize"
        | "language"
        | "formattingRegion"
        | "currencyFormattingRegions"
        | "baseCurrency"
        | "defaultReturnMetric"
        | "timezone"
        | "onboardingCompleted"
        | "menuBarVisible"
        | "syncEnabled"
        | "insightsOverviewLayout"
      >
    >,
  ) => Promise<void>;
  refetch: () => Promise<void>;
}

const SettingsContext = createContext<ExtendedSettingsContextType | undefined>(undefined);

export function SettingsProvider({ children }: { children: ReactNode }) {
  const { data, error, isLoading, isError, refetch } = useSettings();
  const profile = useProfile();
  const { t } = useTranslation("common", { useSuspense: false });
  const [appearanceReady, setAppearanceReady] = useState(false);
  const [appearanceError, setAppearanceError] = useState<string>();
  const [appearanceAttempt, setAppearanceAttempt] = useState(0);
  const [settings, setSettings] = useState<Settings | null>(null);
  const [accountsGrouped, setAccountsGrouped] = useState(true);

  const updateMutation = useSettingsMutation(setSettings, applySettingsToDocument);

  const updateBaseCurrency = async (baseCurrency: Settings["baseCurrency"]) => {
    if (!settings) throw new Error("Settings not loaded");
    await updateMutation.mutateAsync({ baseCurrency });
  };

  // Batch update function
  const updateSettings = async (
    updates: Partial<
      Pick<
        Settings,
        | "themeId"
        | "gainColors"
        | "theme"
        | "font"
        | "textSize"
        | "language"
        | "formattingRegion"
        | "currencyFormattingRegions"
        | "baseCurrency"
        | "defaultReturnMetric"
        | "timezone"
        | "onboardingCompleted"
        | "menuBarVisible"
        | "syncEnabled"
        | "insightsOverviewLayout"
      >
    >,
  ) => {
    if (!settings) throw new Error("Settings not loaded");
    if (updates.themeId !== undefined && !isThemeId(updates.themeId)) {
      throw new Error(`Unknown theme: ${updates.themeId}`);
    }
    if (updates.textSize !== undefined && !isTextSize(updates.textSize)) {
      throw new Error(`Unknown text size: ${updates.textSize}`);
    }
    if (updates.gainColors !== undefined && !isGainColors(updates.gainColors)) {
      throw new Error(`Unknown gain and loss colours: ${updates.gainColors}`);
    }
    await updateMutation.mutateAsync(updates);
  };

  useEffect(() => {
    let cancelled = false;
    if (data) {
      void applySettingsToDocument(data)
        .then(() => {
          if (!cancelled) {
            setSettings(data);
            setAppearanceReady(true);
            setAppearanceError(undefined);
          }
        })
        .catch(() => {
          if (!cancelled)
            setAppearanceError(
              t("profiles.appearanceFailed", {
                defaultValue: "Couldn’t load appearance settings.",
              }),
            );
        });
    }
    return () => {
      cancelled = true;
    };
  }, [data, appearanceAttempt, t]);

  // Cleanup any lingering listeners when provider unmounts
  useEffect(() => {
    return () => {
      try {
        appearanceGeneration += 1;
        themeGeneration += 1;
        activeThemeMode = null;
        cleanupSystemThemeListeners();
      } catch {
        // noop
      }
    };
  }, []);

  // Until a size is picked, a text size changed in iOS Settings applies when the
  // app comes back to the foreground.
  const followsSystemTextSize = settings !== null && settings.textSize === undefined;
  useEffect(() => {
    if (!followsSystemTextSize) return;
    const onVisible = () => {
      if (document.visibilityState !== "visible") return;
      void refreshIosTextScale().then(() => applyTextSize(undefined));
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => document.removeEventListener("visibilitychange", onVisible);
  }, [followsSystemTextSize]);

  const contextValue: ExtendedSettingsContextType = {
    settings,
    isLoading,
    isError,
    updateBaseCurrency,
    updateSettings,
    refetch: async () => {
      await refetch();
    },
    accountsGrouped,
    setAccountsGrouped,
  };
  const formattingRegion = settings ? settings.formattingRegion : "system";
  const uiLocale = settings ? settings.language : DEFAULT_LOCALE;
  const resolvedFormattingLocale = resolveFormattingLocale(formattingRegion);
  const formattingTimezone = settings?.timezone || undefined;
  const currencyFormattingRegions = settings?.currencyFormattingRegions;
  const direction = useDocumentDirection();

  useEffect(() => {
    setAddonLocalizationSnapshot({
      locale: resolvedFormattingLocale,
      uiLocale,
      direction,
      timezone: formattingTimezone,
      currencyFormattingRegions,
    });
  }, [
    resolvedFormattingLocale,
    uiLocale,
    direction,
    formattingTimezone,
    currencyFormattingRegions,
  ]);

  if (settings && !formattingRegion) {
    throw new Error("Loaded settings are missing the required formatting region");
  }
  if (settings && !uiLocale) {
    throw new Error("Loaded settings are missing the required UI language");
  }

  if (!appearanceReady)
    return (
      <StartupScreen error={appearanceError ?? (isError ? String(error) : undefined)}>
        {(isError || appearanceError) && (
          <>
            <Button
              onClick={() => {
                setAppearanceError(undefined);
                setAppearanceAttempt((n) => n + 1);
                void refetch();
              }}
            >
              {t("retry")}
            </Button>
            {profile && (
              <Button variant="ghost" onClick={profile.switchProfile}>
                {t("profiles.switch", { defaultValue: "Switch profile" })}
              </Button>
            )}
          </>
        )}
      </StartupScreen>
    );

  return (
    <SettingsContext.Provider value={contextValue}>
      <FormattingProvider
        locale={formattingRegion}
        uiLocale={uiLocale}
        timezone={formattingTimezone}
        currencyFormattingRegions={settings?.currencyFormattingRegions}
      >
        {children}
      </FormattingProvider>
    </SettingsContext.Provider>
  );
}

export function useSettingsContext() {
  const context = useContext(SettingsContext);
  if (!context) {
    throw new Error("useSettingsContext must be used within a SettingsProvider");
  }
  return context;
}
// The cached theme mode, which index.html also reads before the app loads.
const THEME_STORAGE_KEY = "wealthfolio-theme";

type ThemeMode = "system" | "light" | "dark";

// Keep references to system theme listeners so we can clean up when switching modes
let appearanceGeneration = 0;
// The mode the page and window follow now; `themeGeneration` retires the
// listeners and window calls of the modes before it.
let activeThemeMode: ThemeMode | null = null;
let themeGeneration = 0;
let tauriThemeUnlisten: (() => void) | null = null;
let mediaQueryList: MediaQueryList | null = null;
let mediaQueryUnsubscribe: (() => void) | null = null;

// Apply the resolved theme (light or dark) to the DOM
function applyResolvedTheme(resolved: "light" | "dark") {
  document.documentElement.classList.remove("light", "dark");
  document.documentElement.classList.add(resolved);
  document.documentElement.style.colorScheme = resolved;
}

// Cleanup any existing system listeners
function cleanupSystemThemeListeners() {
  if (tauriThemeUnlisten) {
    try {
      tauriThemeUnlisten();
    } catch {
      // noop
    }
    tauriThemeUnlisten = null;
  }
  if (mediaQueryUnsubscribe) {
    try {
      mediaQueryUnsubscribe();
    } catch {
      // noop
    }
    mediaQueryUnsubscribe = null;
  }
  mediaQueryList = null;
}

// Only desktop windows follow the OS theme; tao's iOS and Android windows
// always report light.
async function getDesktopWindow() {
  if (!isTauri) return null;
  const platform = await getPlatform();
  if (!platform.is_desktop) return null;
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  return getCurrentWindow();
}

// iOS: WKWebView neither scales page text by Dynamic Type nor reports its size,
// so the app measures it. Android's native side sets the scale before load, and
// the web and desktop builds have none.
async function refreshIosTextScale() {
  if (!isTauri) return;
  const platform = await getPlatform();
  if (platform.os === "ios") setSystemTextScale(measureDynamicTypeScale());
}

// Sets <html data-text-size> and caches it for index.html's next start.
function applyTextSize(saved: Settings["textSize"]) {
  const textSize = resolveTextSize(saved);
  document.documentElement.dataset.textSize = textSize;
  try {
    localStorage.setItem(TEXT_SIZE_STORAGE_KEY, textSize);
  } catch {
    // noop – localStorage may be unavailable
  }
  return textSize;
}

// Helper function to apply settings to the document
const applySettingsToDocument = async (newSettings: Settings) => {
  const application = ++appearanceGeneration;
  // Apply the stored language. This is the single source of truth for the UI
  // language — on initial load and on every change (including device-synced ones).
  const language = newSettings.language || DEFAULT_LOCALE;
  if (i18n.language !== language || !i18n.isInitialized) {
    await i18n.changeLanguage(language).catch(() => i18n.changeLanguage(DEFAULT_LOCALE));
  }
  if (application !== appearanceGeneration) return;
  document.documentElement.setAttribute("lang", language);
  setLanguageDirection(language);

  // Theme (palette and shape); an ID this version doesn't know shows Classic.
  const themeId = resolveThemeId(newSettings.themeId);
  document.documentElement.dataset.theme = themeId;
  // Gain and loss colours; a value this version doesn't know shows green up.
  const gainColors = resolveGainColors(newSettings.gainColors);
  document.documentElement.dataset.gainColors = gainColors;

  // Font classes
  document.body.classList.remove("font-mono", "font-sans", "font-serif");
  document.body.classList.add(newSettings.font);

  // Text size scales the root font size. Until one is picked it follows the
  // system's font scale where the app knows one (Android, iOS); an unknown name
  // shows the default.
  await refreshIosTextScale();
  if (application !== appearanceGeneration) return;
  applyTextSize(newSettings.textSize);

  // Cache pre-auth presentation settings so bootstrap UI does not flash defaults.
  // index.html reads these keys before the app loads.
  try {
    localStorage.setItem(THEME_STORAGE_KEY, newSettings.theme);
    localStorage.setItem("wealthfolio-theme-id", themeId);
    localStorage.setItem("wealthfolio-gain-colors", gainColors);
    localStorage.setItem(LANGUAGE_STORAGE_KEY, language);
  } catch {
    // noop – localStorage may be unavailable
  }

  applyThemeMode(resolveThemeMode(newSettings.theme));
};

// As index.html resolves it: anything but system or dark shows light.
function resolveThemeMode(theme: string | null | undefined): ThemeMode {
  return theme === "system" || theme === "dark" ? theme : "light";
}

// Before a profile is unlocked no settings load, so the window would keep its
// startup theme on the unlock screen. Apply the mode index.html painted from
// the cache; the saved settings then find it already set.
export function applyCachedThemeMode() {
  let cached: string | null = null;
  try {
    cached = localStorage.getItem(THEME_STORAGE_KEY);
  } catch {
    // noop – localStorage may be unavailable
  }
  applyThemeMode(resolveThemeMode(cached));
}

// Follows a theme mode on the page and the desktop window. Every settings save
// reapplies the settings, so the same mode again leaves both alone: on Linux each
// native window theme call can wait on the desktop portal, which blocks the UI.
function applyThemeMode(mode: ThemeMode) {
  if (mode === activeThemeMode) return;
  activeThemeMode = mode;
  const generation = ++themeGeneration;
  cleanupSystemThemeListeners();

  if (mode === "system") {
    // Resolve initial theme from media query (immediate), fallback to light
    let initial: "light" | "dark" = "dark";
    if (typeof window !== "undefined" && window.matchMedia) {
      mediaQueryList = window.matchMedia("(prefers-color-scheme: dark)");
      initial = mediaQueryList.matches ? "dark" : "light";
      const handler = (e: MediaQueryListEvent) => applyResolvedTheme(e.matches ? "dark" : "light");
      if (mediaQueryList.addEventListener) {
        mediaQueryList.addEventListener("change", handler);
        mediaQueryUnsubscribe = () => mediaQueryList?.removeEventListener("change", handler);
      } else {
        // Legacy API support - addListener is deprecated but needed for older browsers
        mediaQueryList.addListener(handler);
        mediaQueryUnsubscribe = () => {
          try {
            mediaQueryList?.removeListener(handler);
          } catch {
            // noop
          }
        };
      }
    }
    applyResolvedTheme(initial);
  } else {
    applyResolvedTheme(mode);
  }

  // On desktop, match the window theme
  (async () => {
    try {
      const currentWindow = await getDesktopWindow();
      if (!currentWindow || generation !== themeGeneration) return;
      // Listen before setting: on Linux, setTheme(null) reports the system theme
      // it resolves as a change, so system mode needs no separate theme() read.
      const unlisten = await currentWindow.onThemeChanged(({ payload }) => {
        if (generation !== themeGeneration) return;
        const next = payload === "dark" ? "dark" : "light";
        if (mode === "system") {
          applyResolvedTheme(next);
        } else if (next !== mode) {
          // On Linux a desktop theme change still overrides an explicit window
          // theme (tao #1382); put the explicit one back.
          currentWindow.setTheme(mode).catch(() => logger.error("Error setting window theme."));
        }
      });
      if (generation !== themeGeneration) {
        unlisten();
        return;
      }
      tauriThemeUnlisten = unlisten;
      await currentWindow.setTheme(mode === "system" ? null : mode);
      // macOS reports only the system's own switches, not the theme setTheme(null)
      // resolves, so read it there; outside Linux that costs no portal read.
      if (mode === "system" && (await getPlatform()).os !== "linux") {
        const current = await currentWindow.theme();
        if (generation === themeGeneration && (current === "dark" || current === "light")) {
          applyResolvedTheme(current);
        }
      }
    } catch {
      // Let the next settings apply try again.
      if (generation === themeGeneration) activeThemeMode = null;
      logger.error("Error setting window theme.");
    }
  })();
}
