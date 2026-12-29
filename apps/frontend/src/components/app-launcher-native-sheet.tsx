import { resolveNavigationIcon } from "@/pages/layouts/navigation/navigation-icons";
import {
  NativeListSheet,
  type NativeListSheetRow,
} from "@/pages/layouts/navigation/native/native-list-sheet";
import { Icons } from "@wealthfolio/ui";
import { useTranslation } from "react-i18next";
import { getAccountTypeIcon } from "@/lib/account-type-icons";
import type {
  LauncherAccountItem,
  LauncherActionItem,
  LauncherHoldingItem,
  RecentItem,
} from "./app-launcher";

interface AppLauncherNativeSheetProps {
  /** The items left by the search, as the web launcher lists them. */
  recent: RecentItem[];
  actions: LauncherActionItem[];
  holdings: LauncherHoldingItem[];
  accounts: LauncherAccountItem[];
  isHoldingsLoading: boolean;
  isAccountsLoading: boolean;
  getRecentLabel: (item: RecentItem) => string;
  onSearchChange: (text: string) => void;
  onSelectRecent: (item: RecentItem) => void;
  onSelectAction: (href: string, label: string) => void;
  onSelectHolding: (id: string, symbol: string, name?: string | null) => void;
  onSelectAccount: (id: string, name: string) => void;
  onClose: () => void;
  onUnavailable: () => void;
}

const RECENT_ICONS = {
  holding: Icons.TrendingUp,
  account: Icons.Wallet,
  action: Icons.Clock,
};

/** The launcher as one of the iOS app's system sheets, presented while mounted. */
export function AppLauncherNativeSheet({
  recent,
  actions,
  holdings,
  accounts,
  isHoldingsLoading,
  isAccountsLoading,
  getRecentLabel,
  onSearchChange,
  onSelectRecent,
  onSelectAction,
  onSelectHolding,
  onSelectAccount,
  onClose,
  onUnavailable,
}: AppLauncherNativeSheetProps) {
  const { t } = useTranslation();

  const actionRows = (section: LauncherActionItem["section"]): NativeListSheetRow[] =>
    actions
      .filter((action) => action.section === section)
      .map((action) => {
        const label = action.label ?? action.title;
        return {
          id: `action:${action.href}`,
          title: label,
          icon: resolveNavigationIcon(action.icon, "size-6"),
          isDisabled: action.disabled,
          onSelect: () => onSelectAction(action.href, label),
        };
      });

  const recentRows = recent.map((item): NativeListSheetRow => {
    const RecentIcon = RECENT_ICONS[item.type] ?? Icons.Clock;
    return {
      id: `recent:${item.type}:${item.id}`,
      title: getRecentLabel(item),
      icon: <RecentIcon />,
      iconKey: `recent:${item.type}`,
      onSelect: () => onSelectRecent(item),
    };
  });

  const holdingRows = isHoldingsLoading
    ? [loadingRow("holdings", t("common:component.loading_holdings"))]
    : holdings.map((holding): NativeListSheetRow => ({
        id: `holding:${holding.id}`,
        title: holding.symbol,
        subtitle: holding.name ?? undefined,
        icon: <Icons.TrendingUp />,
        iconKey: "holding",
        onSelect: () => onSelectHolding(holding.id, holding.symbol, holding.name),
      }));

  const accountRows = isAccountsLoading
    ? [loadingRow("accounts", t("common:component.loading_accounts"))]
    : accounts.map((account): NativeListSheetRow => {
        const AccountIcon = getAccountTypeIcon(account.accountType);
        return {
          id: `account:${account.id}`,
          title: account.name,
          icon: <AccountIcon />,
          iconKey: `account:${account.accountType}`,
          onSelect: () => onSelectAccount(account.id, account.name),
        };
      });

  return (
    <NativeListSheet
      title={t("common:component.quick_launch")}
      closeLabel={t("common:close")}
      search={{
        placeholder: t("common:component.search_actions_holdings_accounts"),
        emptyText: t("common:component.no_matches_found"),
        onChange: onSearchChange,
      }}
      sections={[
        { title: t("common:component.recent"), rows: recentRows },
        { title: t("common:add"), rows: actionRows("add") },
        { title: t("common:component.launcher_navigation"), rows: actionRows("navigation") },
        { title: t("common:component.launcher_appearance"), rows: actionRows("appearance") },
        { title: t("common:component.launcher_tools"), rows: actionRows("tools") },
        { title: t("common:component.holdings"), rows: holdingRows },
        { title: t("common:component.accounts"), rows: accountRows },
      ]}
      onClose={onClose}
      onUnavailable={onUnavailable}
    />
  );
}

function loadingRow(list: string, title: string): NativeListSheetRow {
  return { id: `loading:${list}`, title, isDisabled: true };
}
