import { LiquidGlass } from "@/components/liquid-glass";
import { ProfileAvatar } from "@/features/profiles/profile-avatar";
import { useProfile } from "@/features/profiles/profile-context";
import { MobileProfileMenu } from "@/features/profiles/mobile-profile-menu";
import { SyncStatusIcon } from "@/features/wealthfolio-connect/components/sync-status-icon";
import { useAggregatedSyncStatus } from "@/features/wealthfolio-connect/hooks";
import type { AggregatedSyncStatus } from "@/features/wealthfolio-connect/types";
import { useHapticFeedback } from "@/hooks/use-haptic-feedback";
import { usePlatform } from "@/hooks/use-platform";
import { cn } from "@/lib/utils";
import { Icons, Sheet, SheetContent, SheetTitle } from "@wealthfolio/ui";
import { motion } from "motion/react";
import {
  useCallback,
  useEffect,
  useId,
  useRef,
  useState,
  type MouseEvent,
  type ReactNode,
} from "react";
import { useTranslation } from "react-i18next";
import { createPath, Link, useLocation, useNavigate } from "react-router-dom";
import { useMobileStack } from "../mobile-stack/use-mobile-stack";
import { type NavLink, type NavigationProps, isPathActive } from "./app-navigation";
import { NativeListSheet, type NativeListSheetRow } from "./native/native-list-sheet";
import { NativeTabBar } from "./native/native-tab-bar";
import { resolveNavigationIcon } from "./navigation-icons";

const SEARCH_ID = "#search";
const MORE_ID = "#more";
const CONNECT_HREF = "/connect";

/** The dot that `SyncStatusIcon` has for a status, for the native menu to draw. */
const SYNC_BADGES: Partial<Record<AggregatedSyncStatus, NativeListSheetRow["badge"]>> = {
  needs_review: "warning",
  failed: "error",
};

interface MobileNavBarProps {
  navigation: NavigationProps;
  /** The iOS app's native tab bar height in CSS pixels, or null while a web bar shows. */
  onNativeTabBarHeightChange?: (height: number | null) => void;
}

export function MobileNavBar({ navigation, onNativeTabBarHeightChange }: MobileNavBarProps) {
  const { t } = useTranslation();
  const location = useLocation();
  const navigate = useNavigate();
  const [mobileMenuOpen, setMobileMenuOpen] = useState(false);
  const [profileView, setProfileView] = useState(false);
  const [isLandscape, setIsLandscape] = useState(
    () => typeof window !== "undefined" && window.matchMedia("(orientation: landscape)").matches,
  );

  useEffect(() => {
    const query = window.matchMedia("(orientation: landscape)");
    const onOrientationChange = () => setIsLandscape(query.matches);
    onOrientationChange();
    query.addEventListener("change", onOrientationChange);
    return () => query.removeEventListener("change", onOrientationChange);
  }, []);

  const profileContext = useProfile();
  const menuSheetRef = useRef<HTMLDivElement>(null);
  const backButtonRef = useRef<HTMLButtonElement>(null);
  const profileButtonRef = useRef<HTMLButtonElement>(null);
  const showProfileView = (show: boolean) => {
    // Keep focus inside the sheet while its focused button is replaced. Base UI
    // otherwise restores the popup's focus next frame, overriding our target.
    (show ? profileButtonRef : backButtonRef).current
      ?.closest<HTMLElement>('[data-slot="sheet-content"]')
      ?.focus();
    setProfileView(show);
    requestAnimationFrame(() => {
      (show ? backButtonRef : profileButtonRef).current?.focus();
    });
  };
  const closeMenu = () => setMobileMenuOpen(false);
  const { triggerHaptic } = useHapticFeedback();
  const uniqueId = useId();
  const { status: syncStatus } = useAggregatedSyncStatus();
  const stack = useMobileStack();
  // Android gets a Material navigation bar, the iOS app a native one, and a browser the
  // floating glass bar. If the native bar or menu can't be shown, the web one is.
  const { isAndroid, isIOS, isTauri } = usePlatform();
  const [nativeBarUnavailable, setNativeBarUnavailable] = useState(false);
  const [nativeMenuUnavailable, setNativeMenuUnavailable] = useState(false);
  const usesNativeBar = isTauri && isIOS && !nativeBarUnavailable;
  const usesNativeMenu = usesNativeBar && !nativeMenuUnavailable;
  const nativeMenuOpen = usesNativeMenu && mobileMenuOpen && !profileView;
  // Next to the native menu, the web sheet has only the profile page.
  const showsProfilePage = profileView || usesNativeMenu;

  const containerClassName = "pointer-events-none fixed inset-x-0 bottom-0 z-50";
  const buttonClassName =
    "text-foreground relative z-10 flex h-14 w-full items-center justify-center rounded-full transition-colors landscape:size-11";
  const materialItemClassName =
    "group flex min-w-0 flex-1 flex-col items-center justify-center gap-1 outline-none";
  const materialIndicatorClassName = (isActive: boolean) =>
    cn(
      "flex h-8 w-16 items-center justify-center rounded-full transition-colors duration-200 group-focus-visible:ring-2 group-focus-visible:ring-ring",
      isActive
        ? "bg-sidebar-accent text-sidebar-accent-foreground"
        : "text-muted-foreground group-active:bg-muted",
    );
  const materialLabelClassName = (isActive: boolean) =>
    cn(
      "max-w-full truncate px-1 text-xs",
      isActive ? "font-semibold" : "text-muted-foreground font-medium",
    );

  /** Returns false if the page is already open. */
  const openDestination = useCallback(
    (href: string, isActive: boolean) => {
      // A stacked tab opens on the screen it was left on.
      const stackedTab = stack?.config.tabs.find((tab) => tab.rootPath === href);
      if (!stackedTab && isActive) return false;
      triggerHaptic();
      if (stackedTab) stack?.openTab(stackedTab.id);
      else navigate(href);
      return true;
    },
    [triggerHaptic, navigate, stack],
  );

  const handleNavigation = useCallback(
    (event: MouseEvent, href: string, isActive: boolean) => {
      // The Link would navigate again after this handler, adding a second
      // history entry for the same tap.
      if (openDestination(href, isActive)) event.preventDefault();
    },
    [openDestination],
  );

  // A stacked tab is current while its stack is shown, whatever screen is on
  // top: a holding opened from Insights stays in Insights. Other destinations
  // follow the address.
  const isItemActive = (href: string) => {
    const stackedTab = stack?.config.tabs.find((tab) => tab.rootPath === href);
    if (stack && stackedTab) return stack.state.activeTab === stackedTab.id;
    return isPathActive(location.pathname, href);
  };

  const renderIcon = useCallback((icon?: ReactNode) => resolveNavigationIcon(icon, "size-6"), []);

  const openSearch = () => {
    triggerHaptic();
    document.dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "k",
        code: "KeyK",
        keyCode: 75,
        which: 75,
        metaKey: true,
        ctrlKey: true,
        bubbles: true,
        cancelable: true,
      }),
    );
  };

  const handleBarItemClick = (event: MouseEvent, href: string, isActive: boolean) => {
    if (href !== SEARCH_ID) {
      handleNavigation(event, href, isActive);
      return;
    }
    event.preventDefault();
    openSearch();
  };

  const openMenu = () => {
    triggerHaptic();
    setProfileView(false);
    setNativeMenuUnavailable(false);
    setMobileMenuOpen(true);
  };

  const primaryItems = navigation?.primary ?? [];
  const secondaryItems = navigation?.secondary ?? [];
  const pinnedAddonItems = navigation?.pinnedAddons ?? [];
  const addonMenuItems = navigation?.addonMenuItems ?? navigation?.addons ?? [];
  const directPinnedAddonItems = pinnedAddonItems.slice(0, 1);
  const overflowPinnedAddonItems = pinnedAddonItems.slice(1);

  const searchItem = {
    title: t("common:search"),
    href: SEARCH_ID,
    icon: <Icons.Search2 className="size-6" />,
  };

  // Portrait keeps Dashboard, Insights and Holdings one tap away, with Activities first in
  // More. A pinned add-on takes Holdings' place, so the bar never holds more than five
  // items. Landscape has room for one more.
  const portraitPrimaryCount = directPinnedAddonItems.length > 0 ? 2 : 3;
  const visiblePrimaryCount = isLandscape ? portraitPrimaryCount + 1 : portraitPrimaryCount;
  const visibleItems = [
    ...primaryItems.slice(0, visiblePrimaryCount),
    ...directPinnedAddonItems,
    searchItem,
  ].filter(Boolean);

  const addonItems = [...overflowPinnedAddonItems, ...addonMenuItems];
  const standardMenuItems: NavLink[] = [
    ...primaryItems.slice(visiblePrimaryCount),
    ...secondaryItems,
    {
      title: t("common:connect"),
      href: CONNECT_HREF,
      icon: <SyncStatusIcon status={syncStatus} className="size-6" />,
    },
  ];
  const moreItems = [...standardMenuItems, ...addonItems];
  const hasMenu = moreItems.length > 0;

  const openNativeDestination = (href: string) => {
    if (openDestination(href, isItemActive(href))) return;
    // As a Link would, from a page under the destination, such as an add-on's.
    if (createPath(location) !== href) navigate(href);
  };
  const handleNativeTabSelect = (id: string) => {
    if (id === SEARCH_ID) openSearch();
    else if (id === MORE_ID) openMenu();
    else openNativeDestination(id);
  };
  const toNativeMenuRow = (item: NavLink): NativeListSheetRow => ({
    id: item.href,
    title: item.title,
    icon: renderIcon(item.icon),
    ...(item.href === CONNECT_HREF && {
      iconKey: `connect:${syncStatus}`,
      badge: SYNC_BADGES[syncStatus],
    }),
    isActive: isItemActive(item.href),
    onSelect: () => {
      openNativeDestination(item.href);
      closeMenu();
    },
  });
  const profile = profileContext?.profile;
  const nativeProfileRow: NativeListSheetRow | undefined = profile && {
    id: "#profile",
    title: profile.name,
    icon: <ProfileAvatar id={profile.avatarId} animated={false} />,
    isAvatar: true,
    accessibilityLabel: t("common:profiles.menuLabel", { name: profile.name }),
    onSelect: () => setProfileView(true),
  };

  return (
    <div className={containerClassName}>
      {nativeMenuOpen && (
        <NativeListSheet
          title={t("common:layout.more")}
          closeLabel={t("common:layout.close_more_menu")}
          sections={[
            { rows: nativeProfileRow ? [nativeProfileRow] : [] },
            { rows: standardMenuItems.map(toNativeMenuRow) },
            { title: t("common:addons"), rows: addonItems.map(toNativeMenuRow) },
          ]}
          showsChevrons
          onClose={closeMenu}
          onUnavailable={() => setNativeMenuUnavailable(true)}
        />
      )}
      {usesNativeBar ? (
        <NativeTabBar
          items={[
            ...visibleItems.map((item) => ({
              id: item.href,
              title: item.title,
              icon: renderIcon(item.icon),
              isAction: item.href === SEARCH_ID,
            })),
            ...(hasMenu
              ? [
                  {
                    id: MORE_ID,
                    title: t("common:layout.more_options"),
                    icon: <Icons.CirclesFour className="size-6" />,
                    isAction: true,
                  },
                ]
              : []),
          ]}
          selectedId={
            visibleItems.find((item) => isItemActive(item.href))?.href ??
            (moreItems.some((item) => isItemActive(item.href)) ? MORE_ID : null)
          }
          onSelect={handleNativeTabSelect}
          onHeightChange={onNativeTabBarHeightChange}
          onUnavailable={() => setNativeBarUnavailable(true)}
        />
      ) : isAndroid ? (
        // Material 3 navigation bar: flush with the bottom edge and running under the
        // gesture area, labelled destinations, a pill behind the current one.
        // The hairline is drawn over the bar, so the bar is exactly as tall as the
        // content's clearance.
        <div className="bg-sidebar text-sidebar-foreground before:bg-sidebar-border pointer-events-auto relative pb-[var(--mobile-nav-bottom-offset)] before:absolute before:inset-x-0 before:top-0 before:h-px">
          <nav
            aria-label={t("common:layout.primary_navigation")}
            className="flex h-[var(--mobile-nav-ui-height)] items-stretch"
          >
            {visibleItems.map((item) => {
              const isActive = isItemActive(item.href);
              return (
                <Link
                  key={item.href}
                  to={item.href}
                  onClick={(e) => handleBarItemClick(e, item.href, isActive)}
                  aria-label={item.title}
                  aria-current={isActive ? "page" : undefined}
                  className={materialItemClassName}
                >
                  <span className={materialIndicatorClassName(isActive)} aria-hidden="true">
                    {renderIcon(item.icon)}
                  </span>
                  <span className={materialLabelClassName(isActive)} aria-hidden="true">
                    {item.title}
                  </span>
                </Link>
              );
            })}
            {hasMenu && (
              <button
                type="button"
                onClick={openMenu}
                aria-label={t("common:layout.more_options")}
                className={materialItemClassName}
              >
                <span
                  className={materialIndicatorClassName(
                    moreItems.some((item) => isItemActive(item.href)),
                  )}
                  aria-hidden="true"
                >
                  <Icons.CirclesFour className="size-6" />
                </span>
                <span
                  className={materialLabelClassName(
                    moreItems.some((item) => isItemActive(item.href)),
                  )}
                  aria-hidden="true"
                >
                  {t("common:layout.more")}
                </span>
              </button>
            )}
          </nav>
        </div>
      ) : (
        /* Lift off bottom by the design gap while respecting safe area */
        <div className="flex justify-center px-4 pb-[var(--mobile-nav-bottom-offset)]">
          <LiquidGlass
            variant="floating"
            intensity="subtle"
            className={cn(
              "pointer-events-auto w-full px-1 py-1 landscape:w-fit landscape:py-1.5",
              "h-[var(--mobile-nav-ui-height)]",
            )}
          >
            <nav
              aria-label={t("common:layout.primary_navigation")}
              className="grid auto-cols-fr grid-flow-col place-items-center gap-2 landscape:auto-cols-[2.75rem]"
            >
              {visibleItems.map((item) => {
                const isActive = isItemActive(item.href);

                return (
                  <Link
                    to={item.href}
                    onClick={(e) => handleBarItemClick(e, item.href, isActive)}
                    aria-label={item.title}
                    className={buttonClassName}
                    key={item.href}
                    aria-current={isActive ? "page" : undefined}
                  >
                    {isActive && (
                      <motion.div
                        layoutId={`mobile-nav-indicator-${uniqueId}`}
                        className="absolute inset-0 -z-10 rounded-full border border-black/10 bg-black/5 shadow-sm dark:border-white/10 dark:bg-white/10"
                        initial={false}
                        transition={{
                          type: "spring",
                          stiffness: 400,
                          damping: 30,
                        }}
                      />
                    )}
                    <span
                      className="relative flex size-7 shrink-0 items-center justify-center outline-none"
                      aria-hidden="true"
                    >
                      {renderIcon(item.icon)}
                    </span>
                  </Link>
                );
              })}

              {hasMenu && (
                <button
                  onClick={openMenu}
                  aria-label={t("common:layout.more_options")}
                  className={buttonClassName}
                >
                  {moreItems.some((item) => isItemActive(item.href)) && (
                    <motion.div
                      layoutId={`mobile-nav-indicator-${uniqueId}`}
                      className="absolute inset-0 -z-10 rounded-full border border-black/10 bg-black/5 shadow-sm dark:border-white/10 dark:bg-white/10"
                      initial={false}
                      transition={{
                        type: "spring",
                        stiffness: 400,
                        damping: 30,
                      }}
                    />
                  )}
                  <span
                    className="relative flex size-7 shrink-0 items-center justify-center outline-none"
                    aria-hidden="true"
                  >
                    <Icons.CirclesFour className="size-6" />
                  </span>
                </button>
              )}
            </nav>
          </LiquidGlass>
        </div>
      )}

      <Sheet open={mobileMenuOpen && !nativeMenuOpen} onOpenChange={setMobileMenuOpen}>
        <SheetContent
          ref={menuSheetRef}
          // The page doesn't see taps on native views, and would show a keyboard focus
          // ring on the first button: focus the sheet itself, as after a touch.
          initialFocus={usesNativeBar ? menuSheetRef : undefined}
          side="bottom"
          showCloseButton={false}
          fillSafeArea={false}
          // A card floating as far from the bottom edge as from the sides; the home
          // indicator sits over its bottom padding.
          className="bg-background inset-x-2 bottom-[calc(0.5rem-var(--sheet-safe-bottom,0px))] flex flex-col gap-0 overflow-hidden rounded-[2rem] border-0 px-0 pt-0 pb-[max(1.25rem,var(--sheet-safe-bottom,0px))] shadow-2xl outline-none [--overlay-max-height:min(82dvh,45rem)]"
        >
          <div className="bg-muted mx-auto mt-4 h-1.5 w-14 shrink-0 rounded-full" />
          <div className="flex shrink-0 items-center justify-between px-6 pt-5 pb-3">
            <div className="flex min-w-0 items-center gap-3">
              {showsProfilePage && (
                <button
                  ref={backButtonRef}
                  type="button"
                  onClick={() => showProfileView(false)}
                  className="hover:bg-muted flex size-11 shrink-0 items-center justify-center rounded-full"
                  aria-label={t("common:back")}
                >
                  <Icons.ArrowLeft className="size-5 rtl:rotate-180" />
                </button>
              )}
              <SheetTitle
                className={cn("truncate font-semibold", showsProfilePage ? "text-lg" : "text-2xl")}
              >
                {showsProfilePage ? t("common:profiles.yourProfile") : t("common:layout.more")}
              </SheetTitle>
            </div>
            <button
              type="button"
              onClick={() => setMobileMenuOpen(false)}
              className="bg-muted text-foreground hover:bg-muted/80 flex size-11 items-center justify-center rounded-full transition-colors"
              aria-label={t("common:layout.close_more_menu")}
            >
              <Icons.Close className="size-5" />
            </button>
          </div>

          <div className="scrollbar-hide min-h-0 overflow-y-auto px-6">
            {showsProfilePage ? (
              <MobileProfileMenu onAction={closeMenu} />
            ) : (
              <>
                {profileContext?.profile && (
                  <div className="border-border/70 border-b pb-3">
                    <button
                      ref={profileButtonRef}
                      type="button"
                      onClick={() => showProfileView(true)}
                      aria-label={t("common:profiles.menuLabel", {
                        name: profileContext.profile.name,
                      })}
                      className="hover:bg-muted flex min-h-14 w-full items-center gap-4 rounded-lg text-start"
                    >
                      <ProfileAvatar
                        id={profileContext.profile.avatarId}
                        className="mx-0 size-8 shrink-0 rounded-full"
                      />
                      <span className="min-w-0 flex-1 truncate font-semibold">
                        {profileContext.profile.name}
                      </span>
                      <Icons.ChevronRight className="text-muted-foreground size-5 shrink-0 rtl:rotate-180" />
                    </button>
                  </div>
                )}
                <div className="divide-border/70 divide-y">
                  {standardMenuItems.map((item) => {
                    const isActive = isItemActive(item.href);

                    return (
                      <Link
                        key={item.href}
                        to={item.href}
                        onClick={(event) => {
                          handleNavigation(event, item.href, isActive);
                          setMobileMenuOpen(false);
                        }}
                        aria-current={isActive ? "page" : undefined}
                        className={cn(
                          "group flex h-16 items-center gap-4 transition-colors",
                          isActive ? "text-primary" : "text-foreground",
                        )}
                      >
                        <span className="flex size-7 shrink-0 items-center justify-center">
                          {renderIcon(item.icon)}
                        </span>
                        <span className="min-w-0 flex-1 truncate text-lg font-semibold">
                          {item.title}
                        </span>
                        <Icons.ChevronRight className="text-muted-foreground/50 size-5 shrink-0 transition-transform group-hover:translate-x-0.5 rtl:rotate-180 rtl:group-hover:-translate-x-0.5" />
                      </Link>
                    );
                  })}
                </div>

                {addonItems.length > 0 && (
                  <div className="pt-6">
                    <div className="text-muted-foreground pb-3 text-xs font-semibold tracking-[0.35em] uppercase">
                      {t("common:addons")}
                    </div>
                    <div className="divide-border/70 divide-y">
                      {addonItems.map((item) => {
                        const isActive = isItemActive(item.href);

                        return (
                          <Link
                            key={item.href}
                            to={item.href}
                            onClick={(event) => {
                              handleNavigation(event, item.href, isActive);
                              setMobileMenuOpen(false);
                            }}
                            aria-current={isActive ? "page" : undefined}
                            className={cn(
                              "group flex h-16 items-center gap-4 transition-colors",
                              isActive ? "text-primary" : "text-foreground",
                            )}
                          >
                            <span className="flex size-7 shrink-0 items-center justify-center">
                              {renderIcon(item.icon)}
                            </span>
                            <span className="min-w-0 flex-1 truncate text-lg font-semibold">
                              {item.title}
                            </span>
                            <Icons.ChevronRight className="text-muted-foreground/50 size-5 shrink-0 transition-transform group-hover:translate-x-0.5 rtl:rotate-180 rtl:group-hover:-translate-x-0.5" />
                          </Link>
                        );
                      })}
                    </div>
                  </div>
                )}
              </>
            )}
          </div>
        </SheetContent>
      </Sheet>
    </div>
  );
}
