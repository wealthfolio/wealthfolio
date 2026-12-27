import {
  SPENDING_ENTRY_PATH,
  spendingEntryNavigationOptions,
} from "@/features/spending/lib/activity-entry";
import { ActionPalette, type ActionPaletteGroup } from "@/components/action-palette";
import { syncService } from "@/features/devices-sync";
import { useSyncStatus } from "@/features/devices-sync/hooks";
import { SyncStates } from "@/features/devices-sync/types";
import { useSyncBrokerData } from "@/features/wealthfolio-connect/hooks";
import { hasBrokerSync } from "@/features/wealthfolio-connect";
import { useWealthfolioConnect } from "@/features/wealthfolio-connect/providers/wealthfolio-connect-provider";
import {
  useRecalculatePortfolioMutation,
  useUpdatePortfolioMutation,
} from "@/hooks/use-calculate-portfolio";
import { useRefreshHealthStatus } from "@/hooks/use-health";
import type { IncludeInTab } from "@/lib/account-meta";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { useLocation, useNavigate } from "react-router-dom";
import { IncludedAccountsDialog } from "./included-accounts-dialog";

type DashboardView = "investments" | "net-worth" | "spending";

const INCLUDE_IN_TABS: Record<DashboardView, IncludeInTab> = {
  investments: "investments",
  "net-worth": "netWorth",
  spending: "spending",
};

interface DashboardActionsProps {
  view?: DashboardView;
  spendingEnabled?: boolean;
  onAddAsset?: () => void;
  onAddLiability?: () => void;
  compareEnabled?: boolean;
  onCompareToggle?: () => void;
}

export function DashboardActions({
  onAddAsset,
  onAddLiability,
  view = onAddAsset && onAddLiability ? "net-worth" : "investments",
  spendingEnabled = false,
  compareEnabled = false,
  onCompareToggle,
}: DashboardActionsProps) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const location = useLocation();
  const [open, setOpen] = useState(false);
  const [showIncludedAccounts, setShowIncludedAccounts] = useState(false);

  // Portfolio update mutations
  const updatePortfolioMutation = useUpdatePortfolioMutation();
  const recalculatePortfolioMutation = useRecalculatePortfolioMutation();
  const refreshHealthStatus = useRefreshHealthStatus();

  // Wealthfolio Connect sync
  const { isEnabled, isConnected, userInfo } = useWealthfolioConnect();
  const { mutate: syncBrokerData } = useSyncBrokerData();
  const showSyncAction = isEnabled && isConnected && hasBrokerSync(userInfo);

  // Device sync
  const { syncState } = useSyncStatus();
  const showDeviceSyncAction = syncState === SyncStates.READY;

  const groups = useMemo((): ActionPaletteGroup[] => {
    const primaryActions =
      onAddAsset && onAddLiability
        ? [
            {
              icon: Icons.Plus,
              label: t("dashboard:actions.add_asset"),
              onClick: onAddAsset,
            },
            {
              icon: Icons.Plus,
              label: t("dashboard:actions.add_liability"),
              onClick: onAddLiability,
            },
            {
              icon: Icons.Wallet,
              label: t("asset:profile.manage"),
              onClick: () => navigate("/holdings?tab=assets"),
            },
          ]
        : view === "spending"
          ? []
          : [
              {
                icon: Icons.Plus,
                label: t("common:component.add_transaction"),
                onClick: () => navigate("/activities/manage"),
              },
            ];

    return [
      {
        items: [
          ...(view === "spending" && onCompareToggle
            ? [
                {
                  icon: Icons.BarChart,
                  label: t("spending:tabContent.comparePriorPeriod"),
                  checked: compareEnabled,
                  onClick: onCompareToggle,
                },
              ]
            : []),
          ...primaryActions,
          ...(spendingEnabled
            ? [
                {
                  icon: Icons.ArrowUpRight,
                  label: t("spending:cashForm.addExpense"),
                  onClick: () =>
                    navigate(
                      `${SPENDING_ENTRY_PATH}?type=WITHDRAWAL`,
                      spendingEntryNavigationOptions(location),
                    ),
                },
                {
                  icon: Icons.ArrowDownLeft,
                  label: t("spending:cashForm.addIncome"),
                  onClick: () =>
                    navigate(
                      `${SPENDING_ENTRY_PATH}?type=DEPOSIT`,
                      spendingEntryNavigationOptions(location),
                    ),
                },
              ]
            : []),
          ...(view === "spending"
            ? [
                {
                  icon: Icons.ArrowLeftRight,
                  label: t("spending:cashForm.transfer"),
                  onClick: () =>
                    navigate(
                      `${SPENDING_ENTRY_PATH}?type=TRANSFER`,
                      spendingEntryNavigationOptions(location),
                    ),
                },
                {
                  icon: Icons.Plus,
                  label: t("spending:txTab.addTransaction"),
                  onClick: () =>
                    navigate(SPENDING_ENTRY_PATH, spendingEntryNavigationOptions(location)),
                },
              ]
            : []),
          ...(showSyncAction
            ? [
                {
                  icon: Icons.Download,
                  label: t("dashboard:actions.sync_broker_accounts"),
                  onClick: () => syncBrokerData(),
                },
              ]
            : []),
          ...(showDeviceSyncAction
            ? [
                {
                  icon: Icons.CloudSync,
                  label: t("dashboard:actions.sync_devices"),
                  onClick: () => void syncService.triggerSyncCycle(),
                },
              ]
            : []),
          {
            icon: Icons.Refresh,
            label: t("dashboard:actions.update_prices"),
            onClick: () => updatePortfolioMutation.mutate(),
          },
          ...(view === "investments"
            ? [
                {
                  icon: Icons.History,
                  label: t("dashboard:actions.rebuild_full_history"),
                  onClick: () => recalculatePortfolioMutation.mutate(),
                },
              ]
            : []),
          {
            icon: Icons.ListChecks,
            label: t("dashboard:actions.included_accounts"),
            onClick: () => setShowIncludedAccounts(true),
          },
          {
            icon: Icons.ShieldCheck,
            label: t("dashboard:actions.data_health"),
            // A fresh check, as before; the page shows it once it lands.
            onClick: () => {
              void refreshHealthStatus();
              navigate("/health");
            },
          },
        ],
      },
    ];
  }, [
    t,
    navigate,
    location,
    spendingEnabled,
    view,
    onAddAsset,
    onAddLiability,
    compareEnabled,
    onCompareToggle,
    showSyncAction,
    showDeviceSyncAction,
    syncBrokerData,
    updatePortfolioMutation,
    recalculatePortfolioMutation,
    refreshHealthStatus,
  ]);

  return (
    <>
      <ActionPalette
        open={open}
        onOpenChange={setOpen}
        groups={groups}
        trigger={
          <Button
            variant="secondary"
            size="icon-xs"
            className="rounded-full"
            aria-label={t("common:layout.more_options")}
          >
            <Icons.DotsThreeVertical className="size-5" weight="fill" />
          </Button>
        }
      />
      {showIncludedAccounts && (
        <IncludedAccountsDialog
          tab={INCLUDE_IN_TABS[view]}
          onClose={() => setShowIncludedAccounts(false)}
        />
      )}
    </>
  );
}
