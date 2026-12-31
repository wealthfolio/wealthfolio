import {
  SPENDING_ENTRY_PATH,
  spendingEntryNavigationOptions,
} from "@/features/spending/lib/activity-entry";
import { getAccountTypeIcon } from "@/lib/account-type-icons";
import { useSpendingSettings } from "@/features/spending/hooks/use-spending-settings";
import { useAccounts } from "@/hooks/use-accounts";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import {
  useRecalculatePortfolioMutation,
  useUpdatePortfolioMutation,
} from "@/hooks/use-calculate-portfolio";
import { useEveryAccountHoldings } from "@/hooks/use-holdings";
import { useNameComparator } from "@/hooks/use-name-comparator";
import { usePersistentState } from "@/hooks/use-persistent-state";
import { useIsMobileViewport, usePlatform } from "@/hooks/use-platform";
import { HoldingType, PORTFOLIO_SCOPE_ID } from "@/lib/constants";
import { useSettingsContext } from "@/lib/settings-provider";
import { Account } from "@/lib/types";
import { cn } from "@/lib/utils";
import { useNavigation } from "@/pages/layouts/navigation/app-navigation";
import { resolveNavigationIcon } from "@/pages/layouts/navigation/navigation-icons";
import { useNavigationMode } from "@/pages/layouts/navigation/navigation-mode-context";
import {
  Command,
  CommandDialog,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  Icons,
  Sheet,
  SheetContent,
  SheetHeader,
  SheetTitle,
  Spinner,
} from "@wealthfolio/ui";
import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useLocation, useNavigate } from "react-router-dom";
import { AppLauncherNativeSheet } from "./app-launcher-native-sheet";

export interface RecentItem {
  type: "action" | "holding" | "account";
  id: string; // For actions: href, for holdings: symbol, for accounts: accountId
  label: string;
  timestamp: number;
}

// The last two picks, above the Add actions.
const MAX_RECENT_ITEMS = 2;
const RECENT_ITEMS_KEY = "app-launcher-recent-items";

export interface LauncherHoldingItem {
  id: string;
  symbol: string;
  name?: string | null;
}
export interface LauncherAccountItem {
  id: string;
  name: string;
  accountType: Account["accountType"];
}
export interface LauncherActionItem {
  title: string;
  href: string;
  icon?: ReactNode;
  keywords?: string[];
  label?: string;
  disabled?: boolean;
  section?: "add" | "navigation" | "appearance" | "tools";
  searchOnly?: boolean;
}

interface AppLauncherProps {
  /** The app has its phone layout, which a landscape phone does and a narrow iPad doesn't. */
  isPhoneLayout?: boolean;
}

export function AppLauncher({ isPhoneLayout = false }: AppLauncherProps) {
  const { t } = useTranslation();
  const compareNames = useNameComparator();
  const navigate = useNavigate();
  const location = useLocation();
  const [open, setOpen] = useState(false);
  const [search, setSearch] = useState("");
  const navigation = useNavigation();
  const { isEnabled: spendingEnabled } = useSpendingSettings();
  const { accounts, isLoading: isAccountsLoading } = useAccounts();
  const { holdings, isLoading: isHoldingsLoading } = useEveryAccountHoldings({ enabled: open });
  const { isBalanceHidden, toggleBalanceVisibility } = useBalancePrivacy();
  const { updateSettings } = useSettingsContext();
  const { mutate: updatePortfolio, isPending: isUpdatingPortfolio } = useUpdatePortfolioMutation();
  const { mutate: recalculatePortfolio, isPending: isRecalculatingPortfolio } =
    useRecalculatePortfolioMutation();
  const {
    isLaunchBar,
    setMode: setNavigationMode,
    isFocusMode,
    toggleFocusMode,
  } = useNavigationMode();
  const isMobileViewport = useIsMobileViewport();
  // The iOS app shows a system sheet, and the web one if it can't be presented.
  const { isTauri, isIOS } = usePlatform();
  const [nativeSheetUnavailable, setNativeSheetUnavailable] = useState(false);
  const usesNativeSheet = isTauri && isIOS && isPhoneLayout && !nativeSheetUnavailable;
  const iconClassName = isMobileViewport
    ? "text-muted-foreground me-3 h-5 w-5"
    : "text-muted-foreground me-2 h-4 w-4";

  // Recent items state
  const [recentItems, setRecentItems] = usePersistentState<RecentItem[]>(RECENT_ITEMS_KEY, []);

  const addRecentItem = useCallback(
    (item: Omit<RecentItem, "timestamp">) => {
      setRecentItems((prev) => {
        // Remove existing item with same id and type
        const filtered = prev.filter((i) => !(i.id === item.id && i.type === item.type));
        // Add new item at the beginning with timestamp
        const newItem: RecentItem = { ...item, timestamp: Date.now() };
        const updated = [newItem, ...filtered].slice(0, MAX_RECENT_ITEMS);
        return updated;
      });
    },
    [setRecentItems],
  );

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      // Check for Cmd/Ctrl+K or Cmd/Ctrl+P
      const isModifierK =
        (event.metaKey || event.ctrlKey) &&
        !event.shiftKey &&
        !event.altKey &&
        event.key.toLowerCase() === "k";

      const isModifierP =
        (event.metaKey || event.ctrlKey) &&
        !event.shiftKey &&
        !event.altKey &&
        event.key.toLowerCase() === "p";

      if (!isModifierK && !isModifierP) {
        return;
      }

      // Allow native behavior in editable fields
      const target = event.target as HTMLElement | null;
      const tagName = target?.tagName?.toLowerCase();
      const isEditable = target?.isContentEditable;
      if (tagName === "input" || tagName === "textarea" || tagName === "select" || isEditable) {
        return;
      }

      // Prevent browser's default Cmd/Ctrl+K and Cmd/Ctrl+P behavior
      event.preventDefault();
      event.stopPropagation();
      if (nativeSheetUnavailable) {
        // The native sheet is tried again. Its search field always starts empty.
        setNativeSheetUnavailable(false);
        setSearch("");
      }
      // Over the native sheet there are no shortcuts: this is a second tap on Search.
      setOpen((prev) => usesNativeSheet || !prev);
    };

    // Use capture phase to intercept before other handlers
    document.addEventListener("keydown", handleKeyDown, true);
    return () => {
      document.removeEventListener("keydown", handleKeyDown, true);
    };
  }, [nativeSheetUnavailable, usesNativeSheet]);

  useEffect(() => {
    setOpen(false);
    setSearch("");
  }, [location.pathname]);

  // Combine navigation items with additional quick actions
  const actionItems = useMemo<LauncherActionItem[]>(() => {
    // Build smart URL with context awareness and optional activity type
    const buildTransactionUrl = (activityType?: string) => {
      const path = location.pathname;
      const params = new URLSearchParams();

      // Add activity type if provided
      if (activityType) {
        params.set("type", activityType);
      }

      // Check if on account page: /accounts/:id
      const accountRegex = /^\/accounts\/([^/]+)$/;
      const accountMatch = accountRegex.exec(path);
      if (accountMatch) {
        const accountId = accountMatch[1];
        params.set("account", accountId);
        params.set("redirect-to", path);
      }

      // Check if on asset profile page: /holdings/:assetId (only for trade activities)
      if (!activityType || ["BUY", "SELL"].includes(activityType)) {
        const assetRegex = /^\/holdings\/([^/]+)$/;
        const assetMatch = assetRegex.exec(path);
        if (assetMatch) {
          const assetId = decodeURIComponent(assetMatch[1]);
          params.set("assetId", assetId);
          if (!params.has("redirect-to")) {
            params.set("redirect-to", path);
          }
        }
      }

      return `/activities/manage${params.toString() ? `?${params.toString()}` : ""}`;
    };

    // Additional quick actions not in main navigation
    const quickActions: LauncherActionItem[] = [
      ...(spendingEnabled
        ? [
            {
              title: t("spending:cashForm.addExpense"),
              href: `${SPENDING_ENTRY_PATH}?type=WITHDRAWAL`,
              icon: <Icons.ArrowUpRight className="size-6" />,
              keywords: ["expense", "spent", "charge", "spending", "withdrawal"],
              label: t("spending:cashForm.addExpense"),
            },
            {
              title: t("spending:cashForm.addIncome"),
              href: `${SPENDING_ENTRY_PATH}?type=DEPOSIT`,
              icon: <Icons.ArrowDownLeft className="size-6" />,
              keywords: ["income", "received", "salary", "deposit"],
              label: t("spending:cashForm.addIncome"),
            },
          ]
        : []),
      // Navigation mode switch and focus mode do nothing in the phone layout, which a
      // landscape phone and an Android tablet have at any width
      ...(isPhoneLayout || isMobileViewport
        ? []
        : [
            {
              title: isLaunchBar
                ? t("common:component.switch_to_sidebar_navigation")
                : t("common:component.switch_to_floating_navigation"),
              href: isLaunchBar ? "#use-sidebar-navigation" : "#use-launchbar-navigation",
              icon: isLaunchBar ? (
                <Icons.PanelLeft className="size-6" />
              ) : (
                <Icons.RectangleEllipsis className="size-6" />
              ),
              keywords: ["navigation", "sidebar", "floating", "bottom", "switch", "layout"],
              label: isLaunchBar
                ? t("common:component.switch_to_sidebar_navigation")
                : t("common:component.switch_to_floating_navigation"),
            },
            {
              title: isFocusMode
                ? t("common:component.exit_focus_mode")
                : t("common:component.enter_focus_mode"),
              href: "#toggle-focus-mode",
              icon: <Icons.Fullscreen className="size-6" />,
              keywords: ["focus", "hide navigation", "minimal", "distraction-free", "layout"],
              label: t("common:component.toggle_focus_mode"),
            },
          ]),
      {
        title: isBalanceHidden
          ? t("common:component.show_balance")
          : t("common:component.hide_balance"),
        href: "#toggle-privacy",
        icon: isBalanceHidden ? (
          <Icons.Eye className="size-6" />
        ) : (
          <Icons.EyeOff className="size-6" />
        ),
        keywords: ["privacy", "hide", "show", "balance", "toggle", "visibility"],
        label: isBalanceHidden
          ? t("common:component.show_balance")
          : t("common:component.hide_balance"),
      },
      {
        title: t("common:component.theme_light"),
        href: "#theme-light",
        icon: <Icons.Sun className="size-6" />,
        keywords: ["theme", "light", "appearance", "mode"],
        label: t("common:component.theme_light"),
      },
      {
        title: t("common:component.theme_dark"),
        href: "#theme-dark",
        icon: <Icons.Moon className="size-6" />,
        keywords: ["theme", "dark", "appearance", "mode"],
        label: t("common:component.theme_dark"),
      },
      {
        title: t("common:component.theme_system"),
        href: "#theme-system",
        icon: <Icons.Monitor className="size-6" />,
        keywords: ["theme", "system", "appearance", "mode", "auto"],
        label: t("common:component.theme_system"),
      },
      {
        title: t("common:component.update_quotes"),
        href: "#update-portfolio",
        icon: isUpdatingPortfolio ? (
          <Spinner className="size-6" />
        ) : (
          <Icons.Refresh className="size-6" />
        ),
        keywords: ["update", "portfolio", "market data", "quotes", "refresh", "sync"],
        label: isUpdatingPortfolio
          ? t("common:component.updating_quotes")
          : t("common:component.update_quotes_label"),
        disabled: isUpdatingPortfolio,
      },
      {
        title: t("common:component.rebuild_full_history"),
        href: "#recalculate-portfolio",
        icon: isRecalculatingPortfolio ? (
          <Spinner className="size-6" />
        ) : (
          <Icons.Clock className="size-6" />
        ),
        keywords: ["rebuild", "history", "recalculate", "portfolio", "backfill", "full"],
        label: isRecalculatingPortfolio
          ? t("common:component.rebuilding_history")
          : t("common:component.rebuild_full_history_label"),
        disabled: isRecalculatingPortfolio,
      },
      {
        title: t("common:component.record_buy"),
        href: buildTransactionUrl("BUY"),
        icon: <Icons.Plus className="size-6" />,
        keywords: ["buy", "purchase", "trade", "stock", "shares", "record"],
        label: t("common:component.record_buy"),
      },
      {
        title: t("common:component.record_sell"),
        href: buildTransactionUrl("SELL"),
        icon: <Icons.TrendingDown className="size-6" />,
        keywords: ["sell", "sale", "trade", "stock", "shares", "record"],
        label: t("common:component.record_sell"),
      },
      {
        title: t("common:component.record_dividend"),
        href: buildTransactionUrl("DIVIDEND"),
        icon: <Icons.Income className="size-6" />,
        keywords: ["dividend", "income", "payout", "distribution", "record"],
        label: t("common:component.record_dividend"),
      },
      {
        title: t("common:component.record_deposit"),
        href: buildTransactionUrl("DEPOSIT"),
        icon: <Icons.DollarSign className="size-6" />,
        keywords: ["deposit", "add", "money", "cash", "fund", "record"],
        label: t("common:component.record_deposit"),
      },
      {
        title: t("common:component.record_withdrawal"),
        href: buildTransactionUrl("WITHDRAWAL"),
        icon: <Icons.ArrowDown className="size-6" />,
        keywords: ["withdrawal", "withdraw", "money", "cash", "take out", "record"],
        label: t("common:component.record_withdrawal"),
      },
      {
        title: t("common:component.add_holding"),
        href: "/activities/add?tab=holdings",
        icon: <Icons.Wallet className="size-6" />,
        keywords: ["holding", "add", "position", "import", "record"],
        label: t("common:component.add_holding"),
      },
      {
        title: t("common:component.record_interest"),
        href: buildTransactionUrl("INTEREST"),
        icon: <Icons.Percent className="size-6" />,
        keywords: ["interest", "income", "earned", "bank", "record"],
        label: t("common:component.record_interest"),
      },
      {
        title: t("common:component.add_transaction"),
        href: buildTransactionUrl(),
        icon: <Icons.Activity className="size-6" />,
        keywords: ["add", "new", "create", "transaction", "activity", "any"],
        label: t("common:component.add_transaction"),
      },
      {
        title: t("common:component.import_activities"),
        href: "/import",
        icon: <Icons.Import className="size-6" />,
        keywords: ["import", "csv", "upload", "file", "bulk"],
        label: t("common:component.import_activities"),
      },
      {
        title: t("common:component.manage_securities"),
        href: "/settings/securities",
        icon: <Icons.BadgeDollarSign className="size-6" />,
        keywords: ["securities", "assets", "stocks", "manage", "edit", "settings"],
        label: t("common:component.manage_securities"),
      },
      {
        title: t("common:component.manage_accounts"),
        href: "/settings/accounts",
        icon: <Icons.CreditCard className="size-6" />,
        keywords: ["accounts", "manage", "edit", "settings"],
        label: t("common:component.manage_accounts"),
      },
      {
        title: t("common:component.manage_goals"),
        href: "/goals",
        icon: <Icons.Goal className="size-6" />,
        keywords: ["goals", "manage", "edit", "settings"],
        label: t("common:component.manage_goals"),
      },
      {
        title: t("common:component.manage_contribution_limits"),
        href: "/settings/contribution-limits",
        icon: <Icons.TrendingUp className="size-6" />,
        keywords: ["contribution", "limits", "manage", "edit", "settings"],
        label: t("common:component.manage_contribution_limits"),
      },
      {
        title: t("health:page.heading"),
        href: "/health",
        icon: <Icons.ShieldCheck className="size-6" />,
        keywords: ["health", "data", "issues", "problems", "verify", "check", "dismissed"],
        label: t("health:page.heading"),
      },
    ];

    const navItems = [
      ...(navigation.primary ?? []),
      ...(navigation.secondary ?? []),
      ...(navigation.addons ?? []),
    ] as LauncherActionItem[];

    const primaryAddPaths = [
      buildTransactionUrl(),
      `${SPENDING_ENTRY_PATH}?type=WITHDRAWAL`,
      `${SPENDING_ENTRY_PATH}?type=DEPOSIT`,
      "/activities/add?tab=holdings",
    ];
    const groupedQuickActions = quickActions.map((action): LauncherActionItem => {
      const isAdd =
        action.href.startsWith("/activities/") || action.href.startsWith(SPENDING_ENTRY_PATH);
      return {
        ...action,
        section: isAdd
          ? "add"
          : action.href.startsWith("#theme-") ||
              [
                "#toggle-privacy",
                "#toggle-focus-mode",
                "#use-sidebar-navigation",
                "#use-launchbar-navigation",
              ].includes(action.href)
            ? "appearance"
            : "tools",
        searchOnly: isAdd && !primaryAddPaths.includes(action.href),
      };
    });
    const addActions = groupedQuickActions
      .filter((action) => action.section === "add")
      .sort((a, b) => {
        const rank = (href: string) =>
          primaryAddPaths.includes(href) ? primaryAddPaths.indexOf(href) : primaryAddPaths.length;
        return rank(a.href) - rank(b.href);
      });
    return [
      ...addActions,
      ...navItems.map((action): LauncherActionItem => ({ ...action, section: "navigation" })),
      ...groupedQuickActions.filter((action) => action.section !== "add"),
    ];
  }, [
    spendingEnabled,
    isBalanceHidden,
    isLaunchBar,
    isMobileViewport,
    isPhoneLayout,
    isRecalculatingPortfolio,
    isUpdatingPortfolio,
    location.pathname,
    navigation,
    isFocusMode,
    t,
  ]);

  const holdingOptions = useMemo<LauncherHoldingItem[]>(() => {
    if (!holdings?.length) {
      return [];
    }
    const seenSymbols = new Set<string>();
    return holdings
      .filter((holding) => holding.holdingType !== HoldingType.CASH && holding.instrument?.symbol)
      .map((holding) => ({
        id: holding.instrument?.id ?? holding.id,
        symbol: holding.instrument?.symbol ?? "",
        name: holding.instrument?.name ?? null,
      }))
      .filter((holding) => {
        if (seenSymbols.has(holding.symbol)) {
          return false;
        }
        seenSymbols.add(holding.symbol);
        return true;
      })
      .sort((a, b) => a.symbol.localeCompare(b.symbol));
  }, [holdings]);
  const accountOptions = useMemo<LauncherAccountItem[]>(() => {
    if (!accounts?.length) {
      return [];
    }
    return accounts
      .filter((account) => account.id !== PORTFOLIO_SCOPE_ID)
      .map((account) => ({
        id: account.id,
        name: account.name,
        accountType: account.accountType,
      }))
      .sort((a, b) => compareNames(a.name, b.name));
  }, [accounts, compareNames]);
  const handleSelectHolding = (id: string, symbol: string, name?: string | null) => {
    if (!id) {
      return;
    }
    addRecentItem({
      type: "holding",
      id: id,
      label: name ? `${symbol} - ${name}` : symbol,
    });
    setSearch("");
    setOpen(false);
    navigate(`/holdings/${encodeURIComponent(id)}`);
  };
  const handleSelectAccount = (accountId: string, accountName: string) => {
    if (!accountId) {
      return;
    }
    addRecentItem({
      type: "account",
      id: accountId,
      label: accountName,
    });
    setSearch("");
    setOpen(false);
    navigate(`/accounts/${accountId}`);
  };

  const handleSelectAction = (path: string, label?: string) => {
    if (!path) {
      return;
    }

    // Handle special toggle actions (don't track these as recent)
    if (path === "#toggle-privacy") {
      toggleBalanceVisibility();
      setSearch("");
      setOpen(false);
      return;
    }

    if (path === "#theme-light") {
      updateSettings({ theme: "light" });
      setSearch("");
      setOpen(false);
      return;
    }

    if (path === "#theme-dark") {
      updateSettings({ theme: "dark" });
      setSearch("");
      setOpen(false);
      return;
    }

    if (path === "#theme-system") {
      updateSettings({ theme: "system" });
      setSearch("");
      setOpen(false);
      return;
    }

    if (path === "#update-portfolio") {
      if (isUpdatingPortfolio) {
        return;
      }
      updatePortfolio();
      setSearch("");
      setOpen(false);
      return;
    }

    if (path === "#recalculate-portfolio") {
      if (isRecalculatingPortfolio) {
        return;
      }
      recalculatePortfolio();
      setSearch("");
      setOpen(false);
      return;
    }

    if (path === "#use-launchbar-navigation") {
      setNavigationMode("launchbar");
      setSearch("");
      setOpen(false);
      return;
    }

    if (path === "#use-sidebar-navigation") {
      setNavigationMode("sidebar");
      setSearch("");
      setOpen(false);
      return;
    }

    if (path === "#toggle-focus-mode") {
      toggleFocusMode();
      setSearch("");
      setOpen(false);
      return;
    }

    // Track navigable actions as recent
    if (label) {
      addRecentItem({
        type: "action",
        id: path,
        label,
      });
    }

    setSearch("");
    setOpen(false);
    navigate(
      path,
      path.startsWith(`${SPENDING_ENTRY_PATH}?`)
        ? spendingEntryNavigationOptions(location)
        : undefined,
    );
  };

  const handleSelectRecent = (item: RecentItem) => {
    // Update the timestamp for this item (move to front)
    addRecentItem({
      type: item.type,
      id: item.id,
      label: item.label,
    });

    setSearch("");
    setOpen(false);

    switch (item.type) {
      case "holding":
        navigate(`/holdings/${encodeURIComponent(item.id)}`);
        break;
      case "account":
        navigate(`/accounts/${item.id}`);
        break;
      case "action":
        navigate(
          item.id,
          item.id.startsWith(`${SPENDING_ENTRY_PATH}?`)
            ? spendingEntryNavigationOptions(location)
            : undefined,
        );
        break;
    }
  };

  // Filter items based on search
  const searchLower = search.toLowerCase();
  const filteredActions = actionItems.filter((action) => {
    const displayText = (action.label ?? action.title).toLowerCase();
    const keywords = (action.keywords ?? []).map((k) => k.toLowerCase());
    return (
      (!action.searchOnly || !!searchLower) &&
      (displayText.includes(searchLower) || keywords.some((k) => k.includes(searchLower)))
    );
  });

  const filteredHoldings = holdingOptions.filter((holding) => {
    return (
      holding.symbol.toLowerCase().includes(searchLower) ||
      holding.name?.toLowerCase().includes(searchLower)
    );
  });

  const filteredAccounts = accountOptions.filter((account) => {
    return account.name.toLowerCase().includes(searchLower);
  });

  // Filter recent items based on search (only show when searching or when no search)
  const recentLabel = (item: RecentItem) =>
    item.type === "action"
      ? (actionItems.find((action) => action.href === item.id)?.label ?? item.label)
      : item.label;
  // Lists saved when more were kept are cut to the current limit.
  const latestRecent = recentItems.slice(0, MAX_RECENT_ITEMS);
  const filteredRecent = latestRecent.filter((item) => {
    if (!searchLower) return true;
    return recentLabel(item).toLowerCase().includes(searchLower);
  });

  // Show recent items only when there's no search, or when searching and they match
  const showRecent = filteredRecent.length > 0;

  const hasResults =
    filteredActions.length > 0 ||
    filteredHoldings.length > 0 ||
    filteredAccounts.length > 0 ||
    showRecent;

  const renderIcon = (icon?: ReactNode) => resolveNavigationIcon(icon, iconClassName);

  const renderActionGroup = (section: LauncherActionItem["section"], heading: string) => {
    const actions = filteredActions.filter((action) => action.section === section);
    if (!actions.length) return null;
    return (
      <CommandGroup heading={heading}>
        {actions.map((action, index) => {
          const resizedIcon = renderIcon(action.icon);
          const displayText = action.label ?? action.title;

          return (
            <CommandItem
              key={action.href ?? index}
              value={displayText}
              keywords={action.keywords ?? []}
              disabled={action.disabled}
              onSelect={() => handleSelectAction(action.href, displayText)}
              className={cn(isMobileViewport ? "gap-3 py-4 text-base" : undefined)}
            >
              {resizedIcon}
              <span className="font-medium">{displayText}</span>
            </CommandItem>
          );
        })}
      </CommandGroup>
    );
  };

  const commandContent = (
    <>
      <CommandInput
        placeholder={t("common:component.search_actions_holdings_accounts")}
        autoFocus={!isMobileViewport && open}
        value={search}
        onValueChange={setSearch}
        className="text-base"
      />
      <CommandList
        className={cn(
          "flex-1",
          isMobileViewport
            ? "max-h-[calc(80vh-10rem)] px-2 pb-8"
            : "h-[min(26.25rem,calc(100dvh_-_6rem))] max-h-none flex-none",
        )}
      >
        {!hasResults && <CommandEmpty>{t("common:component.no_matches_found")}</CommandEmpty>}
        {showRecent && (
          <CommandGroup heading={t("common:component.recent")}>
            {filteredRecent.map((item) => {
              const getRecentIcon = () => {
                switch (item.type) {
                  case "holding":
                    return <Icons.TrendingUp className={iconClassName} />;
                  case "account":
                    return <Icons.Wallet className={iconClassName} />;
                  case "action":
                    return <Icons.Clock className={iconClassName} />;
                  default:
                    return <Icons.Clock className={iconClassName} />;
                }
              };

              return (
                <CommandItem
                  key={`${item.type}-${item.id}`}
                  value={`recent-${recentLabel(item)}`}
                  onSelect={() => handleSelectRecent(item)}
                  className={cn(isMobileViewport ? "gap-3 py-4 text-base" : undefined)}
                >
                  {getRecentIcon()}
                  <span className="font-medium">{recentLabel(item)}</span>
                  <span className="text-muted-foreground ms-auto text-xs capitalize">
                    {item.type}
                  </span>
                </CommandItem>
              );
            })}
          </CommandGroup>
        )}
        {renderActionGroup("add", t("common:add"))}
        {renderActionGroup("navigation", t("common:component.launcher_navigation"))}
        {renderActionGroup("appearance", t("common:component.launcher_appearance"))}
        {renderActionGroup("tools", t("common:component.launcher_tools"))}
        {(isHoldingsLoading || filteredHoldings.length > 0) && (
          <CommandGroup heading={t("common:component.holdings")}>
            {isHoldingsLoading ? (
              <CommandItem disabled className={cn(isMobileViewport ? "py-4 text-base" : undefined)}>
                {t("common:component.loading_holdings")}
              </CommandItem>
            ) : (
              filteredHoldings.map((holding) => (
                <CommandItem
                  key={holding.id}
                  value={holding.symbol}
                  keywords={[
                    holding.symbol,
                    holding.name ?? "",
                    "holding",
                    "asset",
                    "stock",
                  ].filter((keyword): keyword is string => Boolean(keyword))}
                  onSelect={() => handleSelectHolding(holding.id, holding.symbol, holding.name)}
                  className={cn(isMobileViewport ? "gap-3 py-4 text-base" : undefined)}
                >
                  <Icons.TrendingUp className={iconClassName} />
                  <span className="font-medium">{holding.symbol}</span>
                  {holding.name ? (
                    <span className="text-muted-foreground ms-2 truncate">{holding.name}</span>
                  ) : null}
                </CommandItem>
              ))
            )}
          </CommandGroup>
        )}
        {(isAccountsLoading || filteredAccounts.length > 0) && (
          <CommandGroup heading={t("common:component.accounts")}>
            {isAccountsLoading ? (
              <CommandItem disabled className={cn(isMobileViewport ? "py-4 text-base" : undefined)}>
                {t("common:component.loading_accounts")}
              </CommandItem>
            ) : (
              filteredAccounts.map((account) => {
                const IconComponent = getAccountTypeIcon(account.accountType);
                return (
                  <CommandItem
                    key={account.id}
                    value={account.name}
                    keywords={[account.name, account.accountType, "account"].filter(
                      (keyword): keyword is string => Boolean(keyword),
                    )}
                    onSelect={() => handleSelectAccount(account.id, account.name)}
                    className={cn(isMobileViewport ? "gap-3 py-4 text-base" : undefined)}
                  >
                    <IconComponent className={iconClassName} />
                    <span className="font-medium">{account.name}</span>
                  </CommandItem>
                );
              })
            )}
          </CommandGroup>
        )}
      </CommandList>
    </>
  );

  if (usesNativeSheet) {
    return open ? (
      <AppLauncherNativeSheet
        recent={filteredRecent}
        actions={filteredActions}
        holdings={filteredHoldings}
        accounts={filteredAccounts}
        isHoldingsLoading={isHoldingsLoading}
        isAccountsLoading={isAccountsLoading}
        getRecentLabel={recentLabel}
        onSearchChange={setSearch}
        onSelectRecent={handleSelectRecent}
        onSelectAction={handleSelectAction}
        onSelectHolding={handleSelectHolding}
        onSelectAccount={handleSelectAccount}
        onClose={() => {
          setSearch("");
          setOpen(false);
        }}
        onUnavailable={() => setNativeSheetUnavailable(true)}
      />
    ) : null;
  }

  if (isMobileViewport) {
    return (
      <Sheet open={open} onOpenChange={setOpen}>
        <SheetContent
          side="bottom"
          className="mx-auto flex h-[85vh] w-full max-w-screen-sm flex-col overflow-hidden rounded-t-4xl border-none px-0 pt-4 pb-6"
        >
          <SheetHeader className="px-6">
            <SheetTitle>{t("common:component.quick_launch")}</SheetTitle>
          </SheetHeader>
          <Command
            className={cn(
              "flex flex-1 flex-col bg-transparent",
              "[&_[cmdk-group-heading]]:text-muted-foreground [&_[cmdk-group-heading]]:px-4 [&_[cmdk-group-heading]]:font-medium",
              "[&_[cmdk-group]:not([hidden])_~[cmdk-group]]:pt-0 [&_[cmdk-group]]:px-2",
              "[&_[cmdk-input-wrapper]]:px-5 [&_[cmdk-input]]:h-14 [&_[cmdk-input]]:text-base",
              "[&_[cmdk-item]]:px-4 [&_[cmdk-item]]:py-4 [&_[cmdk-item]_svg]:h-5 [&_[cmdk-item]_svg]:w-5",
              "[&_[data-cmdk-input-wrapper]_svg]:h-5 [&_[data-cmdk-input-wrapper]_svg]:w-5",
            )}
          >
            {commandContent}
          </Command>
        </SheetContent>
      </Sheet>
    );
  }

  return (
    <CommandDialog
      open={open}
      onOpenChange={setOpen}
      title={t("common:component.command_palette")}
      description={t("common:component.command_palette_description")}
      contentClassName="w-[calc(100%_-_2rem)] max-w-180 rounded-[1.75rem] [&>button]:top-6 [&_[cmdk-item]]:rounded-xl [&_[data-cmdk-input-wrapper]]:h-16 [&_[data-cmdk-input-wrapper]]:px-5"
    >
      {commandContent}
    </CommandDialog>
  );
}
export default AppLauncher;
