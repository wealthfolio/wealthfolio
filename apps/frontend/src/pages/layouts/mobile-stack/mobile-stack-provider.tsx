import { listenBackButton } from "@/adapters";
import { usePlatform } from "@/hooks/use-platform";
import {
  useCallback,
  useEffect,
  useEffectEvent,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type ReactNode,
} from "react";
import {
  NavigationType,
  useLocation,
  useNavigate,
  useNavigationType,
  type Location,
} from "react-router-dom";
import { readHistoryIndex } from "./history-index";
import { MobileStackContext, type LeaveAttempt } from "./mobile-stack-contexts";
import {
  applyNavigation,
  coldStart,
  getBackTarget,
  stepsBackToTabRoot,
  topScreen,
  type StackConfig,
  type StackIntent,
  type StackLocation,
} from "./stack-model";

/** Open popups that Back should close before it leaves the screen. */
const OPEN_OVERLAY_SELECTOR = [
  '[role="dialog"][data-open]',
  '[role="alertdialog"][data-open]',
  '[role="menu"][data-open]',
  '[role="listbox"][data-open]',
].join(",");

/** Whether a popup the user can see is open: one of the screen on top, or of no screen. */
function isPopupShown(topScreenId: string | undefined) {
  return [...document.querySelectorAll(OPEN_OVERLAY_SELECTOR)].some((popup) => {
    // A screen kept out of sight keeps its open popups, hidden with it.
    const scope = popup.closest("[data-portal-scope]")?.getAttribute("data-portal-scope");
    return scope === undefined || scope === topScreenId;
  });
}

/** Calls `onChange` whenever a popup may have opened or closed. */
function subscribeToPopups(onChange: () => void) {
  const observer = new MutationObserver(onChange);
  observer.observe(document.body, {
    subtree: true,
    childList: true,
    attributes: true,
    attributeFilter: ["data-open"],
  });
  return () => observer.disconnect();
}

function subscribeToNothing() {
  return () => undefined;
}

/** Closes the popup on top, as its Escape key does. */
function closeTopPopup() {
  (document.activeElement ?? document.body).dispatchEvent(
    new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
  );
}

/** The part of the browser's CloseWatcher used here; TypeScript's DOM types lack it. */
interface CloseWatcherLike {
  onclose: (() => void) | null;
  destroy: () => void;
}

/** The browser's CloseWatcher, through which a page hears Android's Back, where it has one. */
function getCloseWatcher(): (new () => CloseWatcherLike) | undefined {
  if (typeof window === "undefined") return undefined;
  return (window as { CloseWatcher?: new () => CloseWatcherLike }).CloseWatcher;
}

/**
 * Scrolls a screen back to its top, as tapping its tab again does on iOS:
 * whatever scrolls in it, the page itself or the section a page scrolls in.
 */
function scrollScreenToTop(screenId: string) {
  const screen = document.querySelector(`[data-stack-screen="${screenId}"]`);
  if (!screen) return;
  const reduceMotion = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
  for (const element of screen.querySelectorAll<HTMLElement>("*")) {
    if (element.scrollTop > 0 && /(auto|scroll)/.test(getComputedStyle(element).overflowY)) {
      element.scrollTo({ top: 0, behavior: reduceMotion ? "auto" : "smooth" });
    }
  }
}

function toStackLocation(location: Location): StackLocation {
  return {
    pathname: location.pathname,
    search: location.search,
    hash: location.hash,
    state: location.state as unknown,
    key: location.key,
  };
}

interface MobileStackProviderProps {
  config: StackConfig;
  children: ReactNode;
}

/** Tracks the router's navigations as per-tab screen stacks for the phone layout. */
export function MobileStackProvider({ config, children }: MobileStackProviderProps) {
  const location = useLocation();
  const navigationType = useNavigationType();
  const navigate = useNavigate();
  const { isAndroid, isTauri } = usePlatform();
  const isAndroidApp = isTauri && isAndroid;
  // An Android browser that lets the page hear Back (CloseWatcher). Without it,
  // Back there always steps back through history.
  const isAndroidBrowser = !isTauri && isAndroid && getCloseWatcher() !== undefined;
  const [intent, setIntent] = useState<StackIntent | null>(null);
  const [state, setState] = useState(() =>
    coldStart(config, toStackLocation(location), undefined, readHistoryIndex(location) ?? 0),
  );
  const [seenKey, setSeenKey] = useState(location.key);
  const [appWentBack, setAppWentBack] = useState(false);
  const [historyDriven, setHistoryDriven] = useState(false);
  const [popAnimated, setPopAnimated] = useState<boolean | null>(null);
  // Android's app: a tab switch waiting for history to reach its first entry,
  // from the entry it was asked on (`from`).
  const [pendingTabSwitch, setPendingTabSwitch] = useState<{
    tab: string;
    target: StackLocation;
    from: string;
  } | null>(null);
  // Screens holding unsaved work: leaving them goes through the page instead,
  // with the leave to make once the user agrees.
  const leaveGuards = useRef(new Map<string, (proceed: () => void, via: LeaveAttempt) => void>());
  const [guardedScreens, setGuardedScreens] = useState<ReadonlySet<string>>(() => new Set());
  const [unsavedScreens, setUnsavedScreens] = useState<ReadonlySet<string>>(() => new Set());

  // Whether the browser animated a history step itself (a back swipe or back
  // preview), so the screens don't animate it a second time. Listening in the
  // capture phase runs before the router's listener renders the new location.
  useEffect(() => {
    const onPopState = (event: PopStateEvent) =>
      setPopAnimated(
        "hasUAVisualTransition" in event ? Boolean(event.hasUAVisualTransition) : null,
      );
    window.addEventListener("popstate", onPopState, true);
    return () => window.removeEventListener("popstate", onPopState, true);
  }, []);

  // Each navigation becomes one stack update, applied while rendering the new
  // location so the screens never show a frame of the old stack.
  if (location.key !== seenKey && pendingTabSwitch && navigationType === NavigationType.Pop) {
    // The way back to the first history entry, on the way to another tab: not
    // a screen of its own, so only where history stands is noted. The switch
    // itself follows (see below).
    setSeenKey(location.key);
    setState({
      ...state,
      currentKey: location.key,
      index: readHistoryIndex(location) ?? state.entries[location.key]?.index ?? 0,
    });
  } else if (location.key !== seenKey) {
    setSeenKey(location.key);
    setIntent(null);
    setAppWentBack(false);
    setHistoryDriven(navigationType === NavigationType.Pop && !appWentBack);
    setState(
      applyNavigation(
        state,
        {
          action: navigationType,
          location: toStackLocation(location),
          intent,
          index: readHistoryIndex(location),
        },
        config,
      ),
    );
  }

  const back = useCallback(() => {
    const target = getBackTarget(state);
    if (!target || target.viaHistory) {
      setAppWentBack(true);
      void navigate(-1);
      return;
    }
    // History does not lead to the screen under this one (the tab was opened
    // directly on a deeper screen, or reached from another tab), so this entry
    // is replaced by that screen instead.
    const { pathname, search, hash, state: locationState } = target.screen.location;
    setIntent({ type: "popTo", screenId: target.screen.id });
    void navigate({ pathname, search, hash }, { replace: true, state: locationState });
  }, [navigate, state]);

  const openTab = useCallback(
    (tabId: string) => {
      const tab = config.tabs.find((candidate) => candidate.id === tabId);
      if (!tab) return;
      const screens = state.stacks[tabId] ?? [];
      if (state.activeTab === tabId) {
        if (screens.length < 2) {
          if (screens[0]) scrollScreenToTop(screens[0].id);
          return;
        }
        // Back to the tab's first screen through history when the screens above
        // it are the latest entries, so no closed screen stays behind in history.
        const toFirstScreen = () => {
          const steps = stepsBackToTabRoot(state, tabId);
          if (steps) {
            setAppWentBack(true);
            void navigate(-steps);
          } else {
            // In Android's app history holds only the screens shown in this tab,
            // so the first screen takes the shown one's place.
            void navigate(tab.rootPath, { replace: isAndroidApp });
          }
        };
        const leaveGuard = leaveGuards.current.get(screens[screens.length - 1].id);
        if (leaveGuard) leaveGuard(toFirstScreen, "tab");
        else toFirstScreen();
        return;
      }
      const target = screens[screens.length - 1]?.location ?? {
        pathname: tab.rootPath,
        search: "",
        hash: "",
        state: null,
        key: "",
      };
      // In Android's app history holds only the screens pushed in the tab
      // shown: a switch goes back to the first entry and takes its place, so
      // Back walks the tab, then goes to the home tab, then leaves the app.
      if (isAndroidApp && state.index > 0) {
        setPendingTabSwitch({ tab: tabId, target, from: location.key });
        void navigate(-state.index);
        return;
      }
      setIntent({ type: "openTab", tab: tabId });
      const { pathname, search, hash, state: locationState } = target;
      void navigate({ pathname, search, hash }, { replace: isAndroidApp, state: locationState });
    },
    [config.tabs, isAndroidApp, location.key, navigate, state],
  );

  useEffect(() => {
    // History steps back asynchronously: wait for an entry other than the one
    // the switch was asked on, even when the last step was a back already.
    if (
      !pendingTabSwitch ||
      navigationType !== NavigationType.Pop ||
      location.key !== seenKey ||
      location.key === pendingTabSwitch.from
    ) {
      return;
    }
    const { tab, target } = pendingTabSwitch;
    setPendingTabSwitch(null);
    setIntent({ type: "openTab", tab });
    const { pathname, search, hash, state: locationState } = target;
    void navigate({ pathname, search, hash }, { replace: true, state: locationState });
  }, [location.key, navigate, navigationType, pendingTabSwitch, seenKey]);

  const guardScreen = useCallback(
    (screenId: string, onAttempt: (proceed: () => void, via: LeaveAttempt) => void) => {
      leaveGuards.current.set(screenId, onAttempt);
      setGuardedScreens((current) => new Set(current).add(screenId));
      return () => {
        if (leaveGuards.current.get(screenId) === onAttempt) leaveGuards.current.delete(screenId);
        setGuardedScreens((current) => {
          const next = new Set(current);
          next.delete(screenId);
          return next;
        });
      };
    },
    [],
  );

  const markUnsaved = useCallback((screenId: string, unsaved: boolean) => {
    setUnsavedScreens((current) => {
      if (current.has(screenId) === unsaved) return current;
      const next = new Set(current);
      if (unsaved) next.add(screenId);
      else next.delete(screenId);
      return next;
    });
  }, []);

  // Android's Back closes an open popup first, then steps back through the tab
  // like the screen's back button, asking first on a screen with unsaved work.
  // At another tab's first screen it goes to the home tab, as Android apps do.
  // With none of that to do, Android keeps its own Back: leaving the app.
  const canGoBack = getBackTarget(state) !== null;
  const topId = topScreen(state)?.id;
  const watchesPopups = isAndroidApp || isAndroidBrowser;
  const popupShown = useSyncExternalStore(
    watchesPopups ? subscribeToPopups : subscribeToNothing,
    () => watchesPopups && isPopupShown(topId),
  );
  const atOtherTabRoot =
    !canGoBack && state.activeTab !== null && state.activeTab !== config.homeTab;
  const handlesBack = canGoBack || popupShown || (atOtherTabRoot && config.homeTab !== undefined);
  const onAndroidBack = useEffectEvent(() => {
    const leaveGuard = topId ? leaveGuards.current.get(topId) : undefined;
    if (isPopupShown(topId)) {
      closeTopPopup();
    } else if (canGoBack && leaveGuard) {
      leaveGuard(back, "back");
    } else if (canGoBack) {
      back();
    } else if (atOtherTabRoot && config.homeTab) {
      openTab(config.homeTab);
    } else {
      // The popup closed just before the press: what Android would have done.
      void navigate(-1);
    }
  });
  useEffect(() => {
    if (!isAndroidApp || !handlesBack) return;
    let stop: (() => Promise<void>) | undefined;
    let disposed = false;
    void listenBackButton(() => onAndroidBack()).then((unlisten) => {
      if (disposed) void unlisten();
      else stop = unlisten;
    });
    return () => {
      disposed = true;
      void stop?.();
    };
  }, [handlesBack, isAndroidApp]);

  // In an Android browser, Back closes an open popup first too, as in the app;
  // with none open it stays the browser's, stepping back through history. A
  // watcher takes one Back, so another is set while a popup still shows.
  const [closeRequests, setCloseRequests] = useState(0);
  useEffect(() => {
    const CloseWatcher = getCloseWatcher();
    if (!isAndroidBrowser || !popupShown || !CloseWatcher) return;
    const watcher = new CloseWatcher();
    watcher.onclose = () => {
      closeTopPopup();
      setCloseRequests((count) => count + 1);
    };
    return () => watcher.destroy();
  }, [isAndroidBrowser, popupShown, closeRequests]);

  const value = useMemo(
    () => ({
      state,
      config,
      back,
      openTab,
      historyDriven,
      popAnimated,
      guardScreen,
      guardedScreens,
      markUnsaved,
      unsavedScreens,
    }),
    [
      state,
      config,
      back,
      openTab,
      historyDriven,
      popAnimated,
      guardScreen,
      guardedScreens,
      markUnsaved,
      unsavedScreens,
    ],
  );

  return <MobileStackContext.Provider value={value}>{children}</MobileStackContext.Provider>;
}
