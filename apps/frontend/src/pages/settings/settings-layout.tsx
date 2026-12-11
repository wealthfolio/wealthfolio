import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Separator } from "@wealthfolio/ui/components/ui/separator";
import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { Outlet, useLocation, useNavigate } from "react-router-dom";
import { useIsCompactTableViewport, usePlatform } from "@/hooks/use-platform";
import { useRemoteMode } from "@/features/remote-mode/remote-mode-context";
import { SidebarNav } from "./sidebar-nav";
import { cardSurfaceClassName } from "@wealthfolio/ui/components/ui/card";
import { cn } from "@/lib/utils";

export default function SettingsLayout() {
  const { t } = useTranslation();
  const location = useLocation();
  const navigate = useNavigate();
  const { isTauri, isMobile } = usePlatform();
  // The embedded MCP server only ships in the desktop build & web server, not on iOS/Android app.
  const hasMcpServer = !(isTauri && isMobile);
  // In Remote Mode the device never signs in to Connect itself, so the
  // Connect entry is hidden; the Remote server entry (shown whenever this
  // build can offer Remote Mode) is where the server is changed or forgotten.
  const { isRemoteMode, canUseRemoteMode } = useRemoteMode();

  const sections = useMemo(
    () => [
      {
        title: t("settings:nav.sections.preferences"),
        items: [
          {
            title: t("settings:nav.items.general"),
            href: "general",
            subtitle: t("settings:nav.subtitles.general"),
            icon: <Icons.Settings2 className="size-5" />,
          },
          {
            title: t("settings:nav.items.appearance"),
            href: "appearance",
            subtitle: t("settings:nav.subtitles.appearance"),
            icon: <Icons.Monitor className="size-5" />,
          },
        ],
      },
      {
        title: t("settings:nav.sections.finance"),
        items: [
          {
            title: t("settings:nav.items.accounts"),
            href: "accounts",
            subtitle: t("settings:nav.subtitles.accounts"),
            icon: <Icons.CreditCard className="size-5" />,
          },
          {
            title: t("settings:nav.items.portfolios"),
            href: "portfolios",
            subtitle: t("settings:nav.subtitles.portfolios"),
            icon: <Icons.Folder className="size-5" />,
          },
          {
            title: t("settings:nav.items.contribution_limits"),
            href: "contribution-limits",
            subtitle: t("settings:nav.subtitles.contribution_limits"),
            icon: <Icons.TrendingUp className="size-5" />,
          },
          {
            title: t("settings:nav.items.spending"),
            href: "spending",
            subtitle: t("settings:nav.subtitles.spending"),
            icon: <Icons.Wallet className="size-5" />,
          },
        ],
      },
      {
        title: t("settings:nav.sections.data"),
        items: [
          {
            title: t("settings:nav.items.securities"),
            href: "securities",
            subtitle: t("settings:nav.subtitles.securities"),
            icon: <Icons.BadgeDollarSign className="size-5" />,
          },
          {
            title: t("settings:nav.items.classifications"),
            href: "taxonomies",
            subtitle: t("settings:nav.subtitles.classifications"),
            icon: <Icons.Blocks className="size-5" />,
          },
          {
            title: t("settings:nav.items.backup_export"),
            href: "exports",
            subtitle: t("settings:nav.subtitles.backup_export"),
            icon: <Icons.Download className="size-5" />,
          },
        ],
      },
      {
        title: t("settings:nav.sections.connections"),
        items: [
          ...(isRemoteMode
            ? []
            : [
                {
                  title: t("settings:nav.items.connect"),
                  href: "connect",
                  subtitle: t("settings:nav.subtitles.connect"),
                  icon: <Icons.CloudSync2 className="text-info size-6" />,
                },
              ]),
          ...(canUseRemoteMode
            ? [
                {
                  title: t("settings:remoteMode.navItem", {
                    defaultValue: "Remote server",
                  }),
                  href: "remote-server",
                  subtitle: t("settings:remoteMode.navSubtitle", {
                    defaultValue: "Server connection",
                  }),
                  icon: <Icons.Globe className="size-5" />,
                },
              ]
            : []),
          {
            title: t("settings:nav.items.market_data"),
            href: "market-data",
            subtitle: t("settings:nav.subtitles.market_data"),
            icon: <Icons.BarChart className="size-5" />,
          },
          {
            title: t("settings:nav.items.ai_providers"),
            href: "ai-providers",
            subtitle: t("settings:nav.subtitles.ai_providers"),
            icon: <Icons.SparklesOutline className="size-5" />,
          },
          ...(hasMcpServer
            ? [
                {
                  title: t("settings:nav.items.agent_access"),
                  href: "agent-access",
                  subtitle: t("settings:nav.subtitles.agent_access"),
                  icon: <Icons.Brain className="size-5" />,
                },
              ]
            : []),
        ],
      },
      {
        title: t("settings:nav.sections.extensions"),
        items: [
          {
            title: t("settings:nav.items.addons"),
            href: "addons",
            subtitle: t("settings:nav.subtitles.addons"),
            icon: <Icons.Package className="size-5" />,
          },
        ],
      },
      {
        title: t("settings:nav.sections.about"),
        items: [
          {
            title: t("settings:nav.items.about"),
            href: "about",
            subtitle: t("settings:nav.subtitles.about"),
            icon: <Icons.InfoCircle className="size-5" />,
          },
        ],
      },
    ],
    [t, hasMcpServer, isRemoteMode, canUseRemoteMode],
  );

  // Check if we're on the main settings page (mobile) or a specific setting page
  const isMainSettingsPage =
    location.pathname === "/settings" || location.pathname === "/settings/";

  // One tree and one <Outlet />: a CSS-hidden second copy of a page would still
  // run its effects and open portaled dialogs. Only the phone settings list
  // needs the viewport, because it replaces the index page. Same 1024px
  // breakpoint as `lg`.
  const isCompact = useIsCompactTableViewport();

  if (isCompact && isMainSettingsPage) {
    return (
      <div className="settings-root h-screen w-full overflow-x-hidden">
        {/* Mobile Settings List View (carded list with dividers) */}
        <div className="scan-hide-target w-full max-w-full overflow-x-hidden">
          <div className="bg-background/95 supports-backdrop-filter:bg-background/60 pt-safe sticky top-0 z-10 border-b backdrop-blur">
            <div className="flex min-h-15 items-center justify-center px-4">
              <h1 className="text-lg font-semibold">{t("settings:title")}</h1>
            </div>
          </div>
          <div className="space-y-6 p-3 pb-[var(--mobile-nav-total-offset)]">
            {sections.map((section) => (
              <div key={section.title} className="space-y-3">
                <div className="text-muted-foreground px-2 text-xs font-semibold tracking-widest uppercase">
                  {section.title}
                </div>
                <div className={cn(cardSurfaceClassName, "divide-border divide-y overflow-hidden")}>
                  {section.items.map((item) => (
                    <button
                      key={item.href}
                      onClick={() => navigate(item.href)}
                      className="hover:bg-muted/40 flex w-full items-center justify-between gap-3 px-4 py-4 text-start transition-colors active:opacity-90"
                      aria-label={item.title}
                    >
                      <div className="flex min-w-0 flex-1 items-center gap-3">
                        <div className="text-muted-foreground shrink-0">{item.icon}</div>
                        <div className="min-w-0">
                          <div className="text-foreground truncate text-base font-medium">
                            {item.title}
                          </div>
                          {item?.subtitle && (
                            <div className="text-muted-foreground truncate text-sm">
                              {item.subtitle}
                            </div>
                          )}
                        </div>
                      </div>
                      <Icons.ChevronRight className="text-muted-foreground h-4 w-4 shrink-0 rtl:rotate-180" />
                    </button>
                  ))}
                </div>
              </div>
            ))}
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="settings-root h-screen w-full overflow-x-hidden">
      <div className="scan-hide-target pt-safe w-full max-w-full overflow-x-hidden scroll-smooth lg:flex lg:justify-start lg:pt-0">
        {/* At exactly 1024px the global `.flex { overflow-x: hidden }` rule still applies and
            would make this padded box the sidebar's sticky container, pinning the sidebar
            32px lower than its height cap allows. */}
        <div className="flex w-full max-w-full flex-col p-2 pb-[var(--mobile-nav-total-offset)] lg:max-w-6xl lg:!overflow-visible lg:px-2 lg:py-8">
          <div className="hidden lg:block">
            <div className="space-y-0.5">
              <h2 className="text-2xl font-bold tracking-tight">{t("settings:title")}</h2>
            </div>
            <Separator className="my-6" />
          </div>
          <div className="lg:flex lg:gap-10">
            {/* Uncapped, the sidebar makes the page scroll past short content, taking a
                self-scrolling table's header out of view (Securities). Fit it below its
                sticky offset and let it scroll instead, with a thin scrollbar where
                platforms always draw one. */}
            <aside className="hidden w-60 shrink-0 lg:sticky lg:top-24 lg:flex lg:max-h-[calc(100dvh-6rem)] lg:scrollbar-thin lg:flex-col lg:self-start lg:overflow-y-auto">
              <div className="space-y-6">
                {sections.map((section) => (
                  <div key={section.title} className="space-y-2">
                    <div className="text-muted-foreground ps-2 text-sm font-light tracking-widest uppercase">
                      {section.title}
                    </div>
                    <SidebarNav items={section.items} />
                  </div>
                ))}
              </div>
            </aside>
            <div className="min-w-0 lg:mb-8 lg:flex-1">
              <Outlet />
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
