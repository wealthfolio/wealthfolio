import { isWeb } from "@/adapters";
import { isAppleDevice } from "@/lib/device-utils";
import { useAuth } from "@/context/auth-context";
import { ProfileMenu } from "@/features/profiles/profile-menu";
import { cn } from "@/lib/utils";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  buttonVariants,
} from "@wealthfolio/ui";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Separator } from "@wealthfolio/ui/components/ui/separator";
import { usePersistentState } from "@/hooks/use-persistent-state";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useLocation } from "react-router-dom";
import { type NavLink, type NavigationProps, isPathActive } from "./app-navigation";
import { ConnectNavItem } from "./connect-nav-item";
import { resolveNavigationIcon } from "./navigation-icons";

interface AppSidebarProps {
  navigation: NavigationProps;
}

const modKey = isAppleDevice() ? "⌘" : "Ctrl";

export function AppSidebar({ navigation }: AppSidebarProps) {
  const { t } = useTranslation();
  const [collapsed, setCollapsed] = usePersistentState("sidebar-collapsed", true);
  const { logout, requiresAuth } = useAuth();
  const addonMenuItems = navigation?.addonMenuItems ?? navigation?.addons ?? [];

  return (
    <div
      className={cn({
        "light:bg-secondary/50 hidden h-full pt-12 transition-[width] duration-300 ease-in-out motion-reduce:transition-none md:flex md:flex-shrink-0 md:overflow-hidden": true,
        "md:w-sidebar": !collapsed,
        "md:w-sidebar-collapsed": collapsed,
      })}
      data-tauri-drag-region="true"
    >
      <div className="z-20 w-full rounded-xl md:flex">
        <div className="flex w-full flex-col">
          <div className="flex min-h-0 w-full flex-1 flex-col">
            <div
              data-tauri-drag-region="true"
              className="scrollbar-hide min-h-0 flex-1 overflow-y-auto"
            >
              <nav
                data-tauri-drag-region="true"
                aria-label={t("common:layout.sidebar")}
                className="flex shrink-0 flex-col p-2"
              >
                <div
                  data-tauri-drag-region="true"
                  className="draggable flex items-center justify-center pb-6"
                >
                  <Link
                    to="/"
                    aria-label={t("common:app_name")}
                    className="group/logo block shrink-0 [perspective:400px]"
                  >
                    {/* Collapsing flips the logo; hovering turns it a quarter clockwise, as on
                        the website (mirrored while collapsed, hence -90deg). */}
                    <img
                      className={cn(
                        "h-10 w-10 rounded-full bg-transparent shadow-lg transition-transform duration-1000 ease-in-out motion-reduce:transition-none",
                        collapsed
                          ? "motion-safe:[transform:rotateY(180deg)] motion-safe:group-hover/logo:[transform:rotateY(180deg)_rotate(-90deg)]"
                          : "motion-safe:[transform:rotateY(0deg)] motion-safe:group-hover/logo:[transform:rotateY(0deg)_rotate(90deg)]",
                      )}
                      aria-hidden="true"
                      src="/logo.png"
                    />
                  </Link>

                  <span
                    className={cn(
                      "text-md text-foreground/90 ms-2 font-serif text-xl font-bold transition-opacity delay-100 duration-300 ease-in-out",
                      {
                        "sr-only opacity-0": collapsed,
                        "block opacity-100": !collapsed,
                      },
                    )}
                  >
                    Wealthfolio
                  </span>
                </div>

                <Button
                  type="button"
                  variant="ghost"
                  onClick={() => {
                    // Trigger the launcher by dispatching Cmd/Ctrl+K
                    const event = new KeyboardEvent("keydown", {
                      key: "k",
                      code: "KeyK",
                      keyCode: 75,
                      which: 75,
                      metaKey: true,
                      ctrlKey: true,
                      bubbles: true,
                      cancelable: true,
                    });
                    document.dispatchEvent(event);
                  }}
                  className={cn(
                    "text-foreground [&_svg]:size-5! mb-4 h-12 transition-all duration-300 motion-reduce:transition-colors",
                    collapsed
                      ? "justify-center rounded-md"
                      : "bg-muted/50 hover:bg-muted/80 justify-start rounded-full px-4 shadow-none",
                  )}
                  title={t("common:layout.search_shortcut", { shortcut: `${modKey}+K` })}
                >
                  <span aria-hidden="true">
                    <Icons.Search2 className="h-5 w-5 opacity-60" />
                  </span>
                  <span
                    className={cn({
                      "text-muted-foreground ms-2 flex-1 text-start text-sm transition-opacity delay-100 duration-300 ease-in-out": true,
                      "sr-only opacity-0": collapsed,
                      "block opacity-100": !collapsed,
                    })}
                  >
                    {t("common:layout.search")}
                  </span>
                  {!collapsed && (
                    <kbd className="bg-background text-muted-foreground text-2xs pointer-events-none inline-flex h-5 items-center gap-1 rounded border px-1.5 font-mono font-medium opacity-100 select-none">
                      <span className="text-xs">{modKey}</span>K
                    </kbd>
                  )}
                </Button>

                {navigation?.primary?.map((item) => (
                  <NavItem key={item.title} item={item} collapsed={collapsed} />
                ))}

                {navigation?.pinnedAddons?.map((item) => (
                  <PinnedAddonNavItem
                    key={item.id ?? item.href}
                    item={item}
                    collapsed={collapsed}
                    onSetPinned={navigation.setAddonPinned}
                  />
                ))}

                {addonMenuItems.length > 0 && (
                  <AddonsMenu
                    addons={addonMenuItems}
                    collapsed={collapsed}
                    onSetPinned={navigation.setAddonPinned}
                  />
                )}
              </nav>
            </div>

            <div className="flex shrink-0 flex-col p-2">
              <ConnectNavItem collapsed={collapsed} />
              {navigation?.secondary?.map((item) => (
                <NavItem key={item.title} item={item} collapsed={collapsed} />
              ))}
              {isWeb && requiresAuth && (
                <Button
                  type="button"
                  variant="ghost"
                  onClick={logout}
                  className={cn(
                    "text-foreground [&_svg]:size-5! mb-1 h-12 rounded-md transition-all duration-300 motion-reduce:transition-colors",
                    collapsed ? "justify-center" : "justify-start",
                  )}
                  title={t("common:layout.logout")}
                >
                  <span aria-hidden="true">
                    <Icons.LogOut className="h-5 w-5" />
                  </span>
                  <span
                    className={cn({
                      "ms-2 transition-opacity delay-100 duration-300 ease-in-out": true,
                      "sr-only opacity-0": collapsed,
                      "block opacity-100": !collapsed,
                    })}
                  >
                    {t("common:layout.logout")}
                  </span>
                </Button>
              )}
              <Separator className="mt-0" />
              <div className="flex justify-end">
                <Button
                  title={t("common:layout.toggle_sidebar")}
                  variant="ghost"
                  onClick={() => setCollapsed(!collapsed)}
                  className="text-muted-foreground cursor-pointer rounded-md hover:bg-transparent [&_svg]:size-5!"
                  aria-label={
                    collapsed
                      ? t("common:layout.expand_sidebar")
                      : t("common:layout.collapse_sidebar")
                  }
                >
                  <Icons.PanelLeftOpen
                    size={18}
                    className={`h-5 w-5 transition-transform duration-500 ease-in-out ${!collapsed ? "rotate-180" : ""}`}
                    aria-label={
                      collapsed
                        ? t("common:layout.expand_sidebar")
                        : t("common:layout.collapse_sidebar")
                    }
                  />
                </Button>
              </div>
              <div className="flex justify-center pt-1">
                <ProfileMenu collapsed={collapsed} />
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

interface PinnedAddonNavItemProps {
  item: NavLink;
  collapsed: boolean;
  onSetPinned?: (item: NavLink, pinned: boolean) => void;
}

function PinnedAddonNavItem({ item, collapsed, onSetPinned }: PinnedAddonNavItemProps) {
  const { t } = useTranslation();
  if (collapsed || !onSetPinned) {
    return <NavItem item={item} collapsed={collapsed} />;
  }

  return (
    <div className="group relative">
      <NavItem item={item} collapsed={collapsed} className="w-full pe-10" />

      <DropdownMenu>
        <DropdownMenuTrigger
          render={
            <Button
              type="button"
              variant="ghost"
              size="icon"
              className="hover:bg-accent pointer-events-none absolute end-1 top-1/2 z-10 h-8 w-8 -translate-y-1/2 rounded-full opacity-0 transition-opacity group-hover:pointer-events-auto group-hover:opacity-100 focus:pointer-events-auto focus:opacity-100 pointer-coarse:pointer-events-auto pointer-coarse:opacity-100"
              title={t("common:layout.addon_options", { name: item.title })}
              aria-label={t("common:layout.addon_options", { name: item.title })}
            />
          }
        >
          <Icons.MoreHorizontal className="h-4 w-4" />
        </DropdownMenuTrigger>
        <DropdownMenuContent side="bottom" align="start" className="w-48">
          <DropdownMenuItem onClick={() => onSetPinned(item, false)}>
            <Icons.PinOff className="me-2 h-4 w-4" />
            {t("common:layout.unpin_from_sidebar")}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  );
}

interface NavItemProps {
  item: NavLink;
  collapsed: boolean;
  className?: string;
  onClick?: () => void;
}

function NavItem({ item, collapsed, className, ...props }: NavItemProps) {
  const location = useLocation();
  const isActive = isPathActive(location.pathname, item.href);

  return (
    <Link
      key={item.title}
      to={item.href}
      title={item.title}
      aria-current={isActive ? "page" : undefined}
      {...props}
      className={cn(
        buttonVariants({ variant: isActive ? "secondary" : "ghost" }),
        cn(
          "text-foreground [&_svg]:size-5! mb-1 h-12 rounded-md transition-all duration-300 motion-reduce:transition-colors",
          // The selected item is a flat fill, not a raised button.
          isActive && "bg-secondary hover:bg-secondary/80 border-transparent bg-none shadow-none",
          collapsed ? "justify-center" : "justify-start",
          className,
        ),
      )}
    >
      <span aria-hidden="true">{resolveNavigationIcon(item.icon, "h-5 w-5")}</span>

      <span
        className={cn({
          "ms-2 transition-opacity delay-100 duration-300 ease-in-out": true,
          "sr-only opacity-0": collapsed,
          "block opacity-100 pointer-coarse:min-w-0": !collapsed,
        })}
      >
        <span dir="auto" className="block pointer-coarse:truncate">
          {item.title}
        </span>
      </span>
    </Link>
  );
}

interface AddonsMenuProps {
  addons: NavLink[];
  collapsed: boolean;
  onSetPinned?: (item: NavLink, pinned: boolean) => void;
}

function AddonsMenu({ addons, collapsed, onSetPinned }: AddonsMenuProps) {
  const { t } = useTranslation();
  const location = useLocation();
  const [open, setOpen] = useState(false);
  const hasActiveAddon = addons.some((addon) => isPathActive(location.pathname, addon.href));

  return (
    <DropdownMenu open={open} onOpenChange={setOpen}>
      <DropdownMenuTrigger
        render={
          <Button
            variant={hasActiveAddon ? "secondary" : "ghost"}
            className={cn(
              "text-foreground [&_svg]:size-5! mb-1 h-12 rounded-md transition-all duration-300 motion-reduce:transition-colors",
              collapsed ? "justify-center" : "justify-start",
            )}
          />
        }
      >
        <span aria-hidden="true">
          <Icons.Addons className="h-5 w-5" />
        </span>
        <span
          className={cn({
            "ms-2 transition-opacity delay-100 duration-300 ease-in-out": true,
            "sr-only opacity-0": collapsed,
            "block opacity-100": !collapsed,
          })}
        >
          {t("common:addons")}
        </span>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        side={collapsed ? "right" : "bottom"}
        align="start"
        className="w-max max-w-[calc(100vw-2rem)] min-w-56"
      >
        {addons.map((addon) => {
          const isActive = isPathActive(location.pathname, addon.href);
          const pinAddon = () => {
            onSetPinned?.(addon, true);
            setOpen(false);
          };

          return (
            <div
              key={addon.id ?? addon.href}
              className={cn(
                "hover:bg-accent focus-within:bg-accent group flex h-12 items-center rounded-sm transition-colors",
                isActive && "bg-secondary",
              )}
            >
              <DropdownMenuItem
                className="h-12 min-w-0 flex-1 gap-3 px-3 py-3 text-sm font-medium"
                render={<Link to={addon.href} onClick={() => setOpen(false)} />}
              >
                <span
                  aria-hidden="true"
                  className="flex size-5 shrink-0 items-center justify-center"
                >
                  {resolveNavigationIcon(addon.icon, "h-5 w-5")}
                </span>
                <span className="whitespace-nowrap">{addon.title}</span>
              </DropdownMenuItem>
              {onSetPinned && (
                <button
                  type="button"
                  className="hover:bg-background focus:bg-background group-hover:bg-background hover:ring-border focus:ring-border group-hover:ring-border me-1 flex size-8 shrink-0 items-center justify-center rounded-full opacity-0 transition-[background-color,box-shadow,opacity] outline-none group-hover:opacity-100 group-hover:ring-1 hover:ring-1 focus:opacity-100 focus:ring-1 pointer-coarse:opacity-100"
                  title={t("common:layout.pin_to_sidebar")}
                  aria-label={t("common:layout.pin_addon_to_sidebar", { name: addon.title })}
                  onMouseDown={(event) => {
                    event.preventDefault();
                    event.stopPropagation();
                    pinAddon();
                  }}
                  onClick={(event) => {
                    event.preventDefault();
                    event.stopPropagation();
                    pinAddon();
                  }}
                  onKeyDown={(event) => {
                    if (event.key !== "Enter" && event.key !== " ") {
                      return;
                    }

                    event.preventDefault();
                    event.stopPropagation();
                    pinAddon();
                  }}
                >
                  <Icons.Pin className="h-4 w-4" />
                </button>
              )}
            </div>
          );
        })}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
