import { bindDeviceSigningKey, enableDeviceSync, openUrlInBrowser } from "@/adapters";
import { CloudBackupSummary } from "@/pages/settings/exports/cloud-backup-card";
import { ExternalLink } from "@/components/external-link";
import { BankIcon } from "@phosphor-icons/react/dist/csr/Bank";
import { DeviceSyncSection } from "@/features/devices-sync";
import { HouseholdSharingSummaryCard } from "@/features/household-sharing";
import { backendError, backendErrorText } from "@/lib/backend-error";
import { WEALTHFOLIO_CONNECT_PORTAL_URL } from "@/lib/constants";
import { QueryKeys } from "@/lib/query-keys";
import { formatDate } from "@/lib/utils";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ActionConfirm, useDateFormatting, Spinner } from "@wealthfolio/ui";
import { Alert, AlertDescription, AlertTitle } from "@wealthfolio/ui/components/ui/alert";
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@wealthfolio/ui/components/ui/alert-dialog";
import { Avatar, AvatarFallback, AvatarImage } from "@wealthfolio/ui/components/ui/avatar";
import { Badge } from "@wealthfolio/ui/components/ui/badge";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Card, CardContent, CardHeader } from "@wealthfolio/ui/components/ui/card";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@wealthfolio/ui/components/ui/dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@wealthfolio/ui/components/ui/dropdown-menu";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Skeleton } from "@wealthfolio/ui/components/ui/skeleton";
import { Switch } from "@wealthfolio/ui/components/ui/switch";
import { Tooltip, TooltipContent, TooltipTrigger } from "@wealthfolio/ui/components/ui/tooltip";
import { toast } from "@wealthfolio/ui/components/ui/use-toast";
import { useCallback, useRef, useState, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { useNavigate } from "react-router-dom";
import {
  getBrokerUiState,
  isBrokerAccessGated,
  shouldFetchBrokerInventory,
  useBrokerReadiness,
  useCreateBrokerPortal,
  useEmergencyDisconnectAll,
  useRemoveBrokerConnection,
  useUpdateBrokerAccountPreferences,
} from "../hooks/use-broker-readiness";
import { useBrokerRelinkCandidates } from "../hooks/use-broker-relink";
import { REVIEW_ACCOUNTS_URL } from "../lib/account-review";
import { getConnectionName, isBrokerAccountPreparing } from "../lib/connect-overview";
import { hasBrokerSync, isSubscriptionStatusActive } from "../lib/plan-capabilities";
import { useWealthfolioConnect } from "../providers/wealthfolio-connect-provider";
import { listBrokerAccounts, listBrokerConnections } from "../services/broker-service";
import { useSyncBrokerData } from "../hooks/use-sync-broker-data";
import type { BrokerAccount, BrokerConnection } from "../types";
import { BrokerReadinessBanner } from "./broker-readiness-banner";
import { BrokerageLogo } from "./brokerage-logo";
import { PortalLink } from "./portal-link";
import { SubscriptionPlans } from "./subscription-plans";
import { statusSurfaceVariants } from "@wealthfolio/ui/components/ui/status-surface";

// ─────────────────────────────────────────────────────────────────────────────
// Custom Hooks
// ─────────────────────────────────────────────────────────────────────────────

/**
 * Hook to fetch broker connections from the backend.
 */
function useBrokerConnections(isConnected: boolean) {
  return useQuery({
    queryKey: [QueryKeys.BROKER_CONNECTIONS],
    queryFn: listBrokerConnections,
    enabled: isConnected,
    staleTime: 30000,
  });
}

/**
 * Hook to fetch broker accounts from the backend.
 */
function useBrokerAccountsQuery(isConnected: boolean) {
  return useQuery({
    queryKey: [QueryKeys.BROKER_ACCOUNTS],
    queryFn: listBrokerAccounts,
    enabled: isConnected,
    staleTime: 30000,
  });
}

// ─────────────────────────────────────────────────────────────────────────────
// Sub-Components
// ─────────────────────────────────────────────────────────────────────────────

interface ServiceUnavailableCardProps {
  onRetry: () => void;
  isRetrying: boolean;
}

function ServiceUnavailableCard({ onRetry, isRetrying }: ServiceUnavailableCardProps) {
  const { t } = useTranslation();
  return (
    <Card className={statusSurfaceVariants({ status: "warning" })}>
      <CardContent className="py-8">
        <div className="flex flex-col items-center justify-center text-center">
          <div className="text-warning-subtle-foreground mb-4 rounded-full bg-current/15 p-4">
            <Icons.CloudOff className="h-8 w-8" />
          </div>
          <h3 className="text-foreground mb-2 text-base font-medium">
            {t("connect:serviceUnavailable.title")}
          </h3>
          <p className="text-muted-foreground mb-4 max-w-sm text-sm">
            {t("connect:serviceUnavailable.description")}
          </p>
          <Button variant="outline" onClick={onRetry} disabled={isRetrying}>
            {isRetrying ? (
              <>
                <Spinner className="h-4 w-4" />
                {t("connect:serviceUnavailable.retrying")}
              </>
            ) : (
              <>
                <Icons.Refresh className="h-4 w-4" />
                {t("connect:serviceUnavailable.tryAgain")}
              </>
            )}
          </Button>
        </div>
      </CardContent>
    </Card>
  );
}

function BrokerConnectionSkeleton() {
  return (
    <div className="flex items-center gap-4 rounded-lg border p-4">
      <Skeleton className="h-12 w-12 rounded-lg" />
      <div className="flex-1 space-y-2">
        <Skeleton className="h-4 w-32" />
        <Skeleton className="h-3 w-24" />
      </div>
    </div>
  );
}

interface BrokerAccountCardProps {
  account: BrokerAccount;
  connections: BrokerConnection[];
  nested?: boolean;
  useInAppManagement?: boolean;
  canToggleSync?: boolean;
  isUpdatingSync?: boolean;
  onToggleSync?: (accountId: string, authorizationId: string, syncEnabled: boolean) => void;
}

/**
 * Mask account number to show only last 4 characters
 */
function maskAccountNumber(number?: string): string {
  if (!number) return "";
  const last4 = number.slice(-4);
  return `\u2022\u2022${last4}`;
}

/**
 * Get the latest sync date from transactions or holdings
 */
function getLastSyncDate(account: BrokerAccount): string | null {
  const txDate = account.sync_status?.transactions?.last_successful_sync;
  const holdingsDate = account.sync_status?.holdings?.last_successful_sync;
  if (txDate && holdingsDate) {
    return new Date(txDate) > new Date(holdingsDate) ? txDate : holdingsDate;
  }
  return txDate || holdingsDate || null;
}

function BrokerAccountCard({
  account,
  connections,
  nested = false,
  useInAppManagement = false,
  canToggleSync = true,
  isUpdatingSync = false,
  onToggleSync,
}: BrokerAccountCardProps) {
  const dateFormatting = useDateFormatting();

  const { t } = useTranslation();
  const lastSyncDate = getLastSyncDate(account);

  // Find the connection that matches this account's brokerage_authorization
  const connection = connections.find((c) => c.id === account.brokerage_authorization);
  const brokerName = connection
    ? getConnectionName(connection, t("connect:connections.unknownBroker"))
    : account.institution_name || t("connect:connections.unknownBroker");
  const isWaitingForBroker =
    !lastSyncDate && account.sync_enabled && isBrokerAccountPreparing(account);

  const lastSyncedText = isWaitingForBroker
    ? t("connect:status.waitingForBroker", { broker: brokerName })
    : lastSyncDate
      ? t("connect:accounts.dataAsOf", { date: formatDate(lastSyncDate, dateFormatting) })
      : t("connect:accounts.noDataYet");

  const accountId = account.id;
  const authorizationId = account.brokerage_authorization;
  const canEditOwnSyncPreference =
    useInAppManagement &&
    !!accountId &&
    !!authorizationId &&
    account.owner?.is_own_account !== false &&
    !!onToggleSync;
  const accountLabel = account.name || t("connect:accounts.accountFallback");

  return (
    <div className={nested ? "px-3 py-2.5" : "bg-muted/30 rounded-lg border p-3"}>
      <div className="flex items-start gap-3">
        {/* Logo only when rendered outside a parent brokerage group */}
        {!nested && (
          <BrokerageLogo
            brokerage={connection?.brokerage}
            name={account.institution_name || account.name || "B"}
            className="mt-0.5"
          />
        )}

        {/* Main info - takes remaining space */}
        <div className="min-w-0 flex-1">
          {/* Row 1: name + badges + sync toggle/icon */}
          <div className="flex items-center gap-1.5">
            <span className="truncate text-sm font-medium">{accountLabel}</span>
            {account.is_paper && (
              <Badge variant="outline" className="text-2xs h-5 shrink-0">
                {t("connect:accounts.paper")}
              </Badge>
            )}
            {canEditOwnSyncPreference ? (
              <div className="ms-auto flex shrink-0 items-center gap-2">
                <Switch
                  checked={account.sync_enabled}
                  disabled={!canToggleSync || isUpdatingSync}
                  aria-label={t("connect:accounts.toggleSync", { name: accountLabel })}
                  onCheckedChange={(checked) => onToggleSync(accountId, authorizationId, checked)}
                />
              </div>
            ) : (
              <Tooltip>
                <TooltipTrigger
                  className="ms-auto shrink-0"
                  aria-label={
                    account.sync_enabled
                      ? t("connect:accounts.syncEnabled")
                      : t("connect:accounts.excludedFromSync")
                  }
                >
                  {account.sync_enabled ? (
                    <Icons.Eye className="text-info h-3.5 w-3.5 shrink-0" />
                  ) : (
                    <Icons.EyeOff className="text-muted-foreground h-3.5 w-3.5 shrink-0" />
                  )}
                </TooltipTrigger>
                <TooltipContent>
                  {account.sync_enabled
                    ? t("connect:accounts.syncEnabled")
                    : t("connect:accounts.excludedFromSync")}
                </TooltipContent>
              </Tooltip>
            )}
          </div>
          {/* Row 2: metadata + sync time */}
          <div className="text-muted-foreground flex flex-wrap items-center gap-x-1.5 text-xs">
            {!nested && account.institution_name && (
              <span className="truncate">{account.institution_name}</span>
            )}
            {account.number && (
              <>
                {!nested && account.institution_name && (
                  <span className="shrink-0 opacity-40">·</span>
                )}
                <span className="shrink-0">{maskAccountNumber(account.number)}</span>
              </>
            )}
            {account.shared_with_household && (
              <>
                {((!nested && account.institution_name) || account.number) && (
                  <span className="shrink-0 opacity-40">·</span>
                )}
                <span className="flex shrink-0 items-center gap-0.5">
                  <Icons.Users className="h-3 w-3" />
                  {t("connect:accounts.shared")}
                </span>
              </>
            )}
            {/* Sync time inline on sm+ */}
            <span className="ms-auto hidden shrink-0 ps-2 sm:inline">{lastSyncedText}</span>
          </div>
          {/* Row 3: Sync time on its own line on mobile */}
          <p className="text-muted-foreground text-2xs mt-0.5 sm:hidden">{lastSyncedText}</p>
        </div>
      </div>
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Broker Connections Card Component
// ─────────────────────────────────────────────────────────────────────────────

interface BrokerConnectionsCardProps {
  connections: BrokerConnection[];
  accounts: BrokerAccount[];
  isLoading: boolean;
  isLoadingAccounts: boolean;
  onRefresh: () => void;
  isRefreshing: boolean;
  onSyncNow: () => void;
  isSyncing: boolean;
  isSyncDisabled?: boolean;
  readinessBanner?: ReactNode;
  isBrokerGated?: boolean;
  useInAppManagement?: boolean;
  showLegacyPortalLinks?: boolean;
  canConnectBroker?: boolean;
  canManageConnections?: boolean;
  isCreatingPortal?: boolean;
  removingAuthorizationId?: string | null;
  updatingAccountId?: string | null;
  onConnectBroker?: () => void;
  onReconnectBroker?: (authorizationId: string) => void;
  onDisconnectBroker?: (authorizationId: string) => Promise<void>;
  onToggleAccountSync?: (accountId: string, authorizationId: string, syncEnabled: boolean) => void;
  onEmergencyDisconnect?: () => void;
  isEmergencyDisconnecting?: boolean;
  pendingRelinksCount?: number;
  onReviewRelinks?: () => void;
}

function BrokerConnectionsCard({
  connections,
  accounts,
  isLoading,
  isLoadingAccounts,
  onRefresh,
  isRefreshing,
  onSyncNow,
  isSyncing,
  isSyncDisabled = false,
  readinessBanner,
  isBrokerGated = false,
  useInAppManagement = false,
  showLegacyPortalLinks = false,
  canConnectBroker = true,
  canManageConnections = true,
  isCreatingPortal = false,
  removingAuthorizationId = null,
  updatingAccountId = null,
  onConnectBroker,
  onReconnectBroker,
  onDisconnectBroker,
  onToggleAccountSync,
  onEmergencyDisconnect,
  isEmergencyDisconnecting = false,
  pendingRelinksCount = 0,
  onReviewRelinks,
}: BrokerConnectionsCardProps) {
  const { t } = useTranslation();
  const [disconnectTarget, setDisconnectTarget] = useState<{
    id: string;
    name: string;
  } | null>(null);

  const connectionIds = new Set(connections.map((c) => c.id));
  const unmatchedAccounts = accounts.filter(
    (account) =>
      !account.brokerage_authorization || !connectionIds.has(account.brokerage_authorization),
  );
  const hasBrokerData = connections.length > 0 || accounts.length > 0;

  return (
    <>
      <Card>
        <CardContent className="p-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <div className="bg-muted flex h-8 w-8 shrink-0 items-center justify-center rounded-lg">
                <BankIcon weight="duotone" className="text-muted-foreground h-4 w-4" />
              </div>
              <h3 className="text-base font-semibold">{t("connect:page.brokerages")}</h3>
            </div>
            <div className="flex items-center gap-1">
              <Button
                variant="ghost"
                size="icon"
                className="text-muted-foreground hover:text-foreground size-11 sm:size-8"
                aria-label={t("common:refresh")}
                onClick={onRefresh}
                disabled={isRefreshing}
              >
                <Icons.RefreshCw className={`h-4 w-4 ${isRefreshing ? "animate-spin" : ""}`} />
              </Button>
              {!isBrokerGated && hasBrokerData && (
                <Button
                  variant="outline"
                  size="sm"
                  onClick={onSyncNow}
                  disabled={isSyncDisabled || isSyncing}
                >
                  <Icons.CloudSync2 className={`h-4 w-4 ${isSyncing ? "animate-pulse" : ""}`} />
                  {t("connect:sync.syncNow")}
                </Button>
              )}
              {!isBrokerGated && useInAppManagement && onConnectBroker ? (
                connections.length > 0 && (
                  <Button
                    size="sm"
                    variant="outline"
                    onClick={onConnectBroker}
                    disabled={isCreatingPortal || !canConnectBroker}
                  >
                    {isCreatingPortal ? (
                      <Spinner className="me-1.5 h-3.5 w-3.5" />
                    ) : (
                      <Icons.Plus className="me-1.5 h-3.5 w-3.5" />
                    )}
                    {t("connect:connections.connectBroker")}
                  </Button>
                )
              ) : !isBrokerGated && showLegacyPortalLinks ? (
                <PortalLink
                  href={`${WEALTHFOLIO_CONNECT_PORTAL_URL}/connections`}
                  label={t("connect:connections.manage")}
                />
              ) : null}
              {onEmergencyDisconnect && (
                <DropdownMenu>
                  <DropdownMenuTrigger
                    render={
                      <Button
                        variant="ghost"
                        size="icon"
                        className="text-muted-foreground hover:text-foreground size-11 sm:size-8"
                        data-testid="broker-connections-options-trigger"
                        disabled={isEmergencyDisconnecting}
                      />
                    }
                  >
                    <Icons.MoreVertical className="h-4 w-4" />
                    <span className="sr-only">{t("sync:section.options")}</span>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end">
                    <DropdownMenuItem
                      onClick={onEmergencyDisconnect}
                      className="text-destructive focus:text-destructive"
                    >
                      <Icons.Unlink className="me-2 h-4 w-4" />
                      {t("connect:emergencyDisconnect.button")}
                    </DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              )}
            </div>
          </div>

          <div className="mt-4 space-y-3">
            {readinessBanner}
            {!isBrokerGated && pendingRelinksCount > 0 && onReviewRelinks && (
              <Alert variant="warning" role="status" data-testid="pending-relinks-banner">
                <Icons.Link className="h-4 w-4" aria-hidden="true" />
                <div className="flex flex-1 flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
                  <div className="min-w-0">
                    <AlertTitle>
                      {t("connect:relink.attentionTitle", { count: pendingRelinksCount })}
                    </AlertTitle>
                    <AlertDescription className="text-xs">
                      {t("connect:relink.attentionDescription", { count: pendingRelinksCount })}
                    </AlertDescription>
                  </div>
                  <Button
                    size="sm"
                    variant="outline"
                    className="min-h-10 w-full shrink-0 sm:min-h-8 sm:w-auto sm:self-center"
                    onClick={onReviewRelinks}
                  >
                    {t("connect:relink.reviewAction")}
                  </Button>
                </div>
              </Alert>
            )}
            {isBrokerGated ? null : isLoading ? (
              <>
                <BrokerConnectionSkeleton />
                <BrokerConnectionSkeleton />
              </>
            ) : connections.length === 0 && unmatchedAccounts.length === 0 ? (
              <div className="flex flex-col items-center justify-center py-6 text-center">
                <p className="text-muted-foreground text-sm">{t("connect:connections.empty")}</p>
                {useInAppManagement && onConnectBroker ? (
                  <Button
                    className="mt-3"
                    onClick={onConnectBroker}
                    disabled={isCreatingPortal || !canConnectBroker}
                  >
                    {isCreatingPortal ? (
                      <Spinner className="me-2 h-4 w-4" />
                    ) : (
                      <Icons.Plus className="me-2 h-4 w-4" />
                    )}
                    {t("connect:connections.connectBroker")}
                  </Button>
                ) : showLegacyPortalLinks ? (
                  <Button
                    className="mt-3"
                    onClick={() =>
                      openUrlInBrowser(`${WEALTHFOLIO_CONNECT_PORTAL_URL}/connections`)
                    }
                    title={t("connect:opensInBrowser")}
                  >
                    <Icons.Plus className="h-4 w-4" />
                    {t("connect:connections.connectBroker")}
                    <Icons.ExternalLink className="size-4" aria-hidden="true" />
                  </Button>
                ) : null}
              </div>
            ) : (
              <>
                {connections.map((connection) => {
                  const brokerageName =
                    connection.brokerage?.display_name ??
                    connection.brokerage?.name ??
                    t("connect:connections.unknownBroker");
                  const isConnected = connection.status === "connected" && !connection.disabled;
                  const isRemovingThis = removingAuthorizationId === connection.id;
                  const connectionAccounts = accounts.filter(
                    (account) => account.brokerage_authorization === connection.id,
                  );

                  return (
                    <div key={connection.id} className="overflow-hidden rounded-lg border">
                      <div className="bg-muted/30 flex flex-wrap items-center gap-3 p-3">
                        <BrokerageLogo brokerage={connection.brokerage} name={brokerageName} />
                        <span className="min-w-0 flex-1 truncate text-sm font-medium">
                          {brokerageName}
                        </span>
                        <Badge
                          className={`shrink-0 ${
                            isConnected
                              ? "bg-success-subtle text-success-subtle-foreground"
                              : "bg-warning-subtle text-warning-subtle-foreground"
                          }`}
                        >
                          {isConnected
                            ? t("connect:connections.connected")
                            : t("connect:connections.disconnected")}
                        </Badge>
                        {useInAppManagement && onReconnectBroker && onDisconnectBroker && (
                          <div className="flex shrink-0 items-center gap-1">
                            {!isConnected && (
                              <Button
                                size="sm"
                                variant="outline"
                                onClick={() => onReconnectBroker(connection.id)}
                                disabled={
                                  isCreatingPortal || isRemovingThis || !canManageConnections
                                }
                              >
                                {t("connect:connections.reconnect")}
                              </Button>
                            )}
                            <DropdownMenu>
                              <DropdownMenuTrigger
                                render={
                                  <Button
                                    variant="ghost"
                                    size="icon"
                                    className="text-muted-foreground hover:text-foreground size-9 sm:size-8"
                                    data-testid={`connection-options-${connection.id}`}
                                    disabled={isRemovingThis || !canManageConnections}
                                  />
                                }
                              >
                                {isRemovingThis ? (
                                  <Spinner className="h-4 w-4" />
                                ) : (
                                  <Icons.MoreVertical className="h-4 w-4" />
                                )}
                                <span className="sr-only">{t("sync:section.options")}</span>
                              </DropdownMenuTrigger>
                              <DropdownMenuContent align="end">
                                {isConnected && (
                                  <DropdownMenuItem
                                    onClick={() => onReconnectBroker(connection.id)}
                                    disabled={isCreatingPortal}
                                  >
                                    <Icons.RefreshCw className="me-2 h-4 w-4" />
                                    {t("connect:connections.reconnect")}
                                  </DropdownMenuItem>
                                )}
                                <DropdownMenuItem
                                  onClick={() =>
                                    setDisconnectTarget({ id: connection.id, name: brokerageName })
                                  }
                                  className="text-destructive focus:text-destructive"
                                >
                                  <Icons.Unlink className="me-2 h-4 w-4" />
                                  {t("connect:connections.disconnect")}
                                </DropdownMenuItem>
                              </DropdownMenuContent>
                            </DropdownMenu>
                          </div>
                        )}
                      </div>

                      {isLoadingAccounts ? (
                        <div className="border-t p-3">
                          <Skeleton className="h-9 w-full rounded-md" />
                        </div>
                      ) : connectionAccounts.length > 0 ? (
                        <div className="divide-y border-t">
                          {connectionAccounts.map((account) => (
                            <BrokerAccountCard
                              key={account.id}
                              account={account}
                              connections={connections}
                              nested
                              useInAppManagement={useInAppManagement}
                              canToggleSync={canManageConnections}
                              isUpdatingSync={updatingAccountId === account.id}
                              onToggleSync={onToggleAccountSync}
                            />
                          ))}
                        </div>
                      ) : null}
                    </div>
                  );
                })}

                {unmatchedAccounts.length > 0 && (
                  <div className="space-y-2">
                    {unmatchedAccounts.map((account) => (
                      <BrokerAccountCard
                        key={account.id}
                        account={account}
                        connections={connections}
                        useInAppManagement={useInAppManagement}
                        canToggleSync={canManageConnections}
                        isUpdatingSync={updatingAccountId === account.id}
                        onToggleSync={onToggleAccountSync}
                      />
                    ))}
                  </div>
                )}
              </>
            )}
          </div>
        </CardContent>
      </Card>

      <AlertDialog
        open={disconnectTarget !== null}
        onOpenChange={(open) => {
          if (!open && removingAuthorizationId) return;
          if (!open) setDisconnectTarget(null);
        }}
      >
        <AlertDialogContent data-testid="disconnect-connection-dialog">
          <AlertDialogHeader>
            <AlertDialogTitle>
              {t("connect:connections.disconnectTitle", { name: disconnectTarget?.name ?? "" })}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {t("connect:connections.disconnectMessage", { name: disconnectTarget?.name ?? "" })}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={!!removingAuthorizationId}>
              {t("common:cancel")}
            </AlertDialogCancel>
            <Button
              variant="destructive"
              onClick={async () => {
                if (!disconnectTarget || !onDisconnectBroker) return;
                await onDisconnectBroker(disconnectTarget.id);
                setDisconnectTarget(null);
              }}
              disabled={!!removingAuthorizationId}
            >
              {removingAuthorizationId ? (
                <>
                  <Spinner className="me-2 h-4 w-4" />
                  {t("connect:connections.disconnecting")}
                </>
              ) : (
                t("connect:connections.disconnect")
              )}
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Main Component
// ─────────────────────────────────────────────────────────────────────────────

export function ConnectedView() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const {
    user,
    session,
    userInfo,
    signOut,
    isLoading,
    isLoadingUserInfo,
    isUserInfoRateLimited,
    error,
    clearError,
    refetchUserInfo,
  } = useWealthfolioConnect();
  const [isSigningOut, setIsSigningOut] = useState(false);
  const [isRetrying, setIsRetrying] = useState(false);
  const [isSettingUpTrust, setIsSettingUpTrust] = useState(false);
  const [confirmingReauthForConnect, setConfirmingReauthForConnect] = useState(false);
  const [showEmergencyDisconnectDialog, setShowEmergencyDisconnectDialog] = useState(false);
  const [removingAuthorizationId, setRemovingAuthorizationId] = useState<string | null>(null);
  const [updatingAccountId, setUpdatingAccountId] = useState<string | null>(null);
  const deviceSyncRef = useRef<HTMLDivElement | null>(null);
  const queryClient = useQueryClient();

  // Check if user is connected (has a valid session)
  const isConnected = !!session;

  // Check if there's a service unavailable error (failed to fetch user info)
  const isServiceUnavailable = !!error && !userInfo;

  // Check if user has an active subscription
  const hasSubscription = isSubscriptionStatusActive(userInfo?.team?.subscription_status);

  // Check if user's plan includes broker sync
  const showBrokerSync = hasBrokerSync(userInfo);

  // Broker readiness works even without an active subscription (e.g. emergency disconnect / deletion pending).
  const brokerReadinessQuery = useBrokerReadiness({
    enabled: isConnected && !isServiceUnavailable,
  });
  const brokerUi = getBrokerUiState(brokerReadinessQuery);
  const brokerStatus = brokerReadinessQuery.data?.status ?? null;
  const useInAppBrokerManagement = brokerUi.managedIn === "app";
  const isBrokerGated = isBrokerAccessGated(brokerUi);
  const showLegacyPortalLinks = brokerUi.managedIn === "website";
  const showEmergencyDisconnect = !!(
    brokerStatus &&
    (brokerStatus.active_connection_count > 0 ||
      brokerStatus.vault_schema_version >= 1 ||
      brokerStatus.deletion_status === "failed") &&
    brokerStatus.deletion_status !== "pending" &&
    brokerStatus.deletion_status !== "requested"
  );
  const showInlineEmergencyDisconnectCard =
    showEmergencyDisconnect && (!showBrokerSync || brokerStatus?.deletion_status === "failed");
  const showEmergencyDisconnectMenu =
    showBrokerSync && showEmergencyDisconnect && brokerStatus?.deletion_status !== "failed";

  // Hooks - only fetch broker connections and accounts when inventory access is ready
  const canFetchBrokerInventory =
    showBrokerSync && shouldFetchBrokerInventory(brokerReadinessQuery);
  const connectionsQuery = useBrokerConnections(canFetchBrokerInventory);
  const accountsQuery = useBrokerAccountsQuery(canFetchBrokerInventory);
  const relinkCandidatesQuery = useBrokerRelinkCandidates({ enabled: canFetchBrokerInventory });
  const createBrokerPortalMutation = useCreateBrokerPortal();
  const removeBrokerConnectionMutation = useRemoveBrokerConnection();
  const updateAccountPrefsMutation = useUpdateBrokerAccountPreferences();
  const emergencyDisconnectMutation = useEmergencyDisconnectAll();

  // Retry handler for service unavailable state
  const handleRetry = useCallback(async () => {
    setIsRetrying(true);
    try {
      await refetchUserInfo();
    } finally {
      setIsRetrying(false);
    }
  }, [refetchUserInfo]);

  // Sync accounts to local database
  // Sync runs in background, global event listener handles toasts and query invalidation
  const syncToLocalMutation = useSyncBrokerData();

  // Handlers
  const handleSignOut = useCallback(async () => {
    setIsSigningOut(true);
    clearError();
    try {
      await signOut();
    } catch {
      // Error is handled by context
    } finally {
      setIsSigningOut(false);
    }
  }, [clearError, signOut]);

  const scrollToDeviceSync = useCallback(() => {
    deviceSyncRef.current?.scrollIntoView({ behavior: "smooth", block: "start" });
  }, []);

  /**
   * Trust-only device enrollment for Broker Sync.
   * Explicitly keeps Portfolio Device Sync OFF (`portfolioSyncEnabled: false`).
   * Returns true if this device is now trusted and ready for signed broker requests.
   */
  const handleSetUpDeviceTrust = useCallback(async (): Promise<boolean> => {
    if (brokerStatus?.device?.trusted && !brokerStatus.device.signing_key_bound) {
      setIsSettingUpTrust(true);
      try {
        await bindDeviceSigningKey();
        await Promise.all([
          queryClient.invalidateQueries({ queryKey: ["sync"] }),
          queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_READINESS] }),
        ]);
        toast.success(t("connect:security.trustSetUpSuccess"));
        return true;
      } catch (err) {
        const normalized = backendError(err);
        toast.error(
          normalized
            ? backendErrorText(normalized, t)
            : err instanceof Error
              ? err.message
              : t("connect:errors.unknown"),
        );
        return false;
      } finally {
        setIsSettingUpTrust(false);
      }
    }
    if (brokerStatus && brokerStatus.trusted_device_count > 0) {
      scrollToDeviceSync();
      return false;
    }
    setIsSettingUpTrust(true);
    try {
      const result = await enableDeviceSync({ portfolioSyncEnabled: false });
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["sync"] }),
        queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_READINESS] }),
      ]);
      if (result.needsPairing || result.state === "ORPHANED") {
        scrollToDeviceSync();
        return false;
      }
      toast.success(t("connect:security.trustSetUpSuccess"));
      return true;
    } catch (err) {
      const normalized = backendError(err);
      toast.error(
        normalized
          ? backendErrorText(normalized, t)
          : err instanceof Error
            ? err.message
            : t("connect:errors.unknown"),
      );
      return false;
    } finally {
      setIsSettingUpTrust(false);
    }
  }, [brokerStatus, queryClient, scrollToDeviceSync, t]);

  const handleConnectBroker = useCallback(async () => {
    switch (brokerUi.connectAction) {
      case "sign_in_again":
        setConfirmingReauthForConnect(true);
        return;
      case "pair_again":
      case "reset":
        // Device Sync shows the matching way to repair this device.
        scrollToDeviceSync();
        return;
      case "set_up_trust":
        if (!(await handleSetUpDeviceTrust())) return;
        break;
      case "blocked":
        return;
    }
    createBrokerPortalMutation.mutate(undefined);
  }, [
    brokerUi.connectAction,
    createBrokerPortalMutation,
    handleSetUpDeviceTrust,
    scrollToDeviceSync,
  ]);

  const handleReconnectBroker = useCallback(
    (authorizationId: string) => {
      createBrokerPortalMutation.mutate({ reconnectAuthorizationId: authorizationId });
    },
    [createBrokerPortalMutation],
  );

  const handleDisconnectBroker = useCallback(
    async (authorizationId: string) => {
      setRemovingAuthorizationId(authorizationId);
      try {
        await removeBrokerConnectionMutation.mutateAsync({ authorizationId });
      } finally {
        setRemovingAuthorizationId(null);
      }
    },
    [removeBrokerConnectionMutation],
  );

  const handleToggleAccountSync = useCallback(
    async (accountId: string, authorizationId: string, syncEnabled: boolean) => {
      setUpdatingAccountId(accountId);
      try {
        await updateAccountPrefsMutation.mutateAsync({
          accountId,
          authorizationId,
          syncEnabled,
        });
      } finally {
        setUpdatingAccountId(null);
      }
    },
    [updateAccountPrefsMutation],
  );

  // Derived state
  const connections = connectionsQuery.data ?? [];
  const brokerAccounts = accountsQuery.data ?? [];
  const isLoadingConnections = connectionsQuery.isLoading;
  const isLoadingAccounts = accountsQuery.isLoading;
  const isSyncing = syncToLocalMutation.isPending;

  return (
    <div className="space-y-6">
      {/* Account Card */}
      <Card>
        <CardContent className="p-4">
          <div className="flex items-center gap-3">
            <Avatar className="h-12 w-12">
              <AvatarImage
                src={user?.user_metadata?.avatar_url}
                alt={user?.email ?? t("connect:account.userAvatar")}
              />
              <AvatarFallback className="bg-success-subtle">
                <span className="text-success-subtle-foreground text-lg font-semibold">
                  {(userInfo?.full_name?.[0] ?? user?.email?.[0] ?? "U").toUpperCase()}
                </span>
              </AvatarFallback>
            </Avatar>
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2">
                <h3 className="truncate text-base font-semibold">
                  {userInfo?.full_name ??
                    user?.email?.split("@")[0] ??
                    t("connect:account.userFallback")}
                </h3>
                {hasSubscription && (
                  <Badge className="text-2xs bg-success-subtle text-success-subtle-foreground h-5 shrink-0 px-2 font-medium">
                    {t("connect:account.active")}
                  </Badge>
                )}
              </div>
              <p className="text-muted-foreground truncate text-sm">{user?.email}</p>
            </div>
            <ActionConfirm
              handleConfirm={handleSignOut}
              isPending={isSigningOut}
              confirmTitle={t("connect:account.signOutTitle")}
              confirmMessage={t("connect:account.signOutMessage")}
              confirmButtonText={t("connect:account.signOutConfirm")}
              pendingText={t("connect:account.signingOut")}
              cancelButtonText={t("common:cancel")}
              confirmButtonVariant="destructive"
              button={
                <Button
                  variant="outline"
                  size="sm"
                  className="text-muted-foreground hover:text-foreground shrink-0"
                  disabled={isSigningOut || isLoading}
                >
                  {isSigningOut ? (
                    <Spinner className="h-4 w-4" />
                  ) : (
                    <Icons.LogOut className="h-4 w-4" />
                  )}
                  <span>{t("connect:account.signOut")}</span>
                </Button>
              }
            />
          </div>
        </CardContent>
      </Card>

      {/* Show loading skeleton only during initial load (not refreshes) */}
      {!isServiceUnavailable && !userInfo && (
        <Card>
          <CardHeader>
            <Skeleton className="h-5 w-48" />
            <Skeleton className="mt-2 h-4 w-72" />
          </CardHeader>
          <CardContent>
            <div className="space-y-3">
              <Skeleton className="h-20 w-full rounded-lg" />
              <Skeleton className="h-20 w-full rounded-lg" />
            </div>
          </CardContent>
        </Card>
      )}

      {/* Show Service Unavailable card when API is down */}
      {isServiceUnavailable && (
        <ServiceUnavailableCard
          onRetry={handleRetry}
          isRetrying={isRetrying || isLoadingUserInfo || isUserInfoRateLimited}
        />
      )}

      {/* Show Subscription Plans if user has no active subscription (keep mounted during refresh) */}
      {!isServiceUnavailable && !hasSubscription && !!userInfo && (
        <>
          <Alert role="status" className="bg-muted/30">
            <Icons.PauseCircle className="h-4 w-4" aria-hidden="true" />
            <AlertTitle>{t("connect:subscription.syncPausedTitle")}</AlertTitle>
            <AlertDescription>{t("connect:subscription.syncPausedDescription")}</AlertDescription>
          </Alert>
          <SubscriptionPlans
            enabled={isConnected && !hasSubscription}
            onRefresh={refetchUserInfo}
            isRefreshing={isLoadingUserInfo || isUserInfoRateLimited}
          />
        </>
      )}

      {/* Standalone readiness banner only when Broker Connections card is not rendered (e.g. expired plan) */}
      {!isServiceUnavailable && !showBrokerSync && brokerUi.message !== "none" && (
        <BrokerReadinessBanner
          uiState={brokerUi}
          onRetryReadiness={() => void brokerReadinessQuery.refetch()}
          isRetryingReadiness={brokerReadinessQuery.isFetching}
          onSetUpDeviceTrust={() => void handleSetUpDeviceTrust()}
          isSettingUpTrust={isSettingUpTrust}
          onRequestReauth={handleSignOut}
          isRequestingReauth={isSigningOut}
          onRepairDevice={scrollToDeviceSync}
        />
      )}

      {/* Contextual sign-in confirmation when a schema-0 trusted device clicks Connect with a stale session */}
      <Dialog open={confirmingReauthForConnect} onOpenChange={setConfirmingReauthForConnect}>
        <DialogContent className="sm:max-w-md" data-testid="connect-reauth-confirm-dialog">
          <DialogHeader>
            <DialogTitle>{t("connect:security.reauthConfirmTitle")}</DialogTitle>
            <DialogDescription>{t("connect:security.reauthConfirmMessage")}</DialogDescription>
          </DialogHeader>
          <DialogFooter className="gap-2">
            <Button
              variant="outline"
              onClick={() => setConfirmingReauthForConnect(false)}
              disabled={isSigningOut}
            >
              {t("common:cancel")}
            </Button>
            <Button
              onClick={() => {
                setConfirmingReauthForConnect(false);
                void handleSignOut();
              }}
              disabled={isSigningOut}
            >
              {isSigningOut ? (
                <>
                  <Spinner className="me-2 h-4 w-4" />
                  {t("connect:account.signingOut")}
                </>
              ) : (
                t("connect:security.signInAgain")
              )}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Devices & Trust Section - Security foundation, shown right below Account */}
      {hasSubscription && (
        <div ref={deviceSyncRef}>
          <DeviceSyncSection />
        </div>
      )}

      {/* Unified Brokerages Card (connections + nested accounts) */}
      {showBrokerSync && (
        <BrokerConnectionsCard
          connections={connections}
          accounts={brokerAccounts}
          isLoading={isLoadingConnections}
          isLoadingAccounts={isLoadingAccounts}
          onRefresh={() => {
            if (canFetchBrokerInventory) {
              void connectionsQuery.refetch();
              void accountsQuery.refetch();
              void relinkCandidatesQuery.refetch();
            }
            void brokerReadinessQuery.refetch();
          }}
          isRefreshing={
            connectionsQuery.isFetching ||
            accountsQuery.isFetching ||
            relinkCandidatesQuery.isFetching ||
            brokerReadinessQuery.isFetching
          }
          onSyncNow={() => syncToLocalMutation.mutate()}
          isSyncing={isSyncing}
          isSyncDisabled={
            accountsQuery.isFetching || (useInAppBrokerManagement && !brokerUi.canManageConnections)
          }
          readinessBanner={
            !isServiceUnavailable && brokerUi.message !== "none" ? (
              <BrokerReadinessBanner
                embedded
                uiState={brokerUi}
                onRetryReadiness={() => void brokerReadinessQuery.refetch()}
                isRetryingReadiness={brokerReadinessQuery.isFetching}
                // Avoid stacking a duplicate setup CTA below the Trusted Devices card when this
                // device is not yet trusted; keep the action when the device is already trusted
                // and only needs its signing key bound (or when Trusted Devices is not rendered).
                onSetUpDeviceTrust={
                  !hasSubscription ||
                  (brokerStatus?.device?.trusted && !brokerStatus.device.signing_key_bound)
                    ? () => void handleSetUpDeviceTrust()
                    : undefined
                }
                isSettingUpTrust={isSettingUpTrust}
                onRequestReauth={handleSignOut}
                isRequestingReauth={isSigningOut}
                onRepairDevice={scrollToDeviceSync}
              />
            ) : undefined
          }
          isBrokerGated={isBrokerGated}
          useInAppManagement={useInAppBrokerManagement}
          showLegacyPortalLinks={showLegacyPortalLinks}
          canConnectBroker={brokerUi.connectAction !== "blocked"}
          canManageConnections={brokerUi.canManageConnections}
          isCreatingPortal={createBrokerPortalMutation.isPending || isSettingUpTrust}
          removingAuthorizationId={removingAuthorizationId}
          updatingAccountId={updatingAccountId}
          onConnectBroker={() => void handleConnectBroker()}
          onReconnectBroker={handleReconnectBroker}
          onDisconnectBroker={handleDisconnectBroker}
          onToggleAccountSync={(accountId, authorizationId, syncEnabled) =>
            void handleToggleAccountSync(accountId, authorizationId, syncEnabled)
          }
          onEmergencyDisconnect={
            showEmergencyDisconnectMenu ? () => setShowEmergencyDisconnectDialog(true) : undefined
          }
          isEmergencyDisconnecting={emergencyDisconnectMutation.isPending}
          pendingRelinksCount={relinkCandidatesQuery.data?.length ?? 0}
          onReviewRelinks={() => navigate(REVIEW_ACCOUNTS_URL)}
        />
      )}

      {/* Encrypted Household Balance Sharing Summary */}
      {!isServiceUnavailable && <HouseholdSharingSummaryCard />}

      {/* Cloud Backups Summary */}
      <CloudBackupSummary />

      {/* Inline Emergency Disconnect Card — surfaced directly only for failed disconnection or expired plan */}
      {!isServiceUnavailable && showInlineEmergencyDisconnectCard && (
        <Card className="border-destructive/20" data-testid="emergency-disconnect-card">
          <CardContent className="p-4">
            <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
              <div className="min-w-0">
                <h3 className="text-sm font-semibold">{t("connect:emergencyDisconnect.title")}</h3>
                <p className="text-muted-foreground mt-1 text-xs leading-relaxed">
                  {t("connect:emergencyDisconnect.description")}
                </p>
                {brokerStatus && !brokerStatus.recent_auth_valid && (
                  <p className="text-warning mt-1.5 text-xs">
                    {t("connect:emergencyDisconnect.recentAuthHint")}
                  </p>
                )}
              </div>
              <ActionConfirm
                handleConfirm={() => void emergencyDisconnectMutation.mutateAsync(undefined)}
                isPending={emergencyDisconnectMutation.isPending}
                confirmTitle={t("connect:emergencyDisconnect.confirmTitle")}
                confirmMessage={t("connect:emergencyDisconnect.confirmMessage")}
                confirmButtonText={
                  brokerStatus?.deletion_status === "failed"
                    ? t("connect:emergencyDisconnect.retryButton")
                    : t("connect:emergencyDisconnect.confirmButton")
                }
                pendingText={t("connect:emergencyDisconnect.disconnecting")}
                cancelButtonText={t("common:cancel")}
                confirmButtonVariant="destructive"
                button={
                  <Button
                    variant="outline"
                    size="sm"
                    className="text-destructive hover:text-destructive shrink-0 self-start sm:self-center"
                    disabled={emergencyDisconnectMutation.isPending}
                  >
                    {emergencyDisconnectMutation.isPending ? (
                      <Spinner className="me-2 h-3.5 w-3.5" />
                    ) : (
                      <Icons.Unlink className="me-2 h-3.5 w-3.5" />
                    )}
                    {brokerStatus?.deletion_status === "failed"
                      ? t("connect:emergencyDisconnect.retryButton")
                      : t("connect:emergencyDisconnect.button")}
                  </Button>
                }
              />
            </div>
          </CardContent>
        </Card>
      )}

      {/* Upgrade callout for basic plan users */}
      {hasSubscription && !showBrokerSync && (
        <Card className="border-primary/20 bg-primary/5">
          <CardContent className="p-4">
            <div className="flex items-center justify-between gap-3">
              <div>
                <h3 className="text-sm font-medium">{t("connect:upgrade.title")}</h3>
                <p className="text-muted-foreground mt-0.5 text-xs">
                  {t("connect:upgrade.description")}
                </p>
              </div>
              <Button
                size="sm"
                title={t("connect:opensInBrowser")}
                onClick={() =>
                  openUrlInBrowser(`${WEALTHFOLIO_CONNECT_PORTAL_URL}/settings/billing`)
                }
              >
                {t("connect:upgrade.button")}
                <Icons.ExternalLink className="ms-1 h-3.5 w-3.5" aria-hidden="true" />
              </Button>
            </div>
          </CardContent>
        </Card>
      )}

      {/* Controlled Emergency Disconnect dialog opened from the Broker Connections overflow menu */}
      <AlertDialog
        open={showEmergencyDisconnectDialog}
        onOpenChange={(open) => {
          if (!open && emergencyDisconnectMutation.isPending) return;
          setShowEmergencyDisconnectDialog(open);
        }}
      >
        <AlertDialogContent data-testid="emergency-disconnect-dialog">
          <AlertDialogHeader>
            <AlertDialogTitle>{t("connect:emergencyDisconnect.confirmTitle")}</AlertDialogTitle>
            <AlertDialogDescription>
              {t("connect:emergencyDisconnect.confirmMessage")}
            </AlertDialogDescription>
          </AlertDialogHeader>
          {brokerStatus && !brokerStatus.recent_auth_valid && (
            <p className="text-warning text-xs leading-relaxed">
              {t("connect:emergencyDisconnect.recentAuthHint")}
            </p>
          )}
          <AlertDialogFooter>
            <AlertDialogCancel disabled={emergencyDisconnectMutation.isPending}>
              {t("common:cancel")}
            </AlertDialogCancel>
            <Button
              variant="destructive"
              onClick={async () => {
                try {
                  await emergencyDisconnectMutation.mutateAsync(undefined);
                  setShowEmergencyDisconnectDialog(false);
                } catch {
                  // Error toast handled by mutation
                }
              }}
              disabled={emergencyDisconnectMutation.isPending}
            >
              {emergencyDisconnectMutation.isPending ? (
                <>
                  <Spinner className="me-2 h-4 w-4" />
                  {t("connect:emergencyDisconnect.disconnecting")}
                </>
              ) : (
                t("connect:emergencyDisconnect.confirmButton")
              )}
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      {/* Privacy Footnote */}
      <footer className="border-t pt-4">
        <p className="text-muted-foreground text-center text-xs leading-relaxed">
          <Trans
            i18nKey="connect:privacy.footnote"
            components={{
              privacyLink: (
                <ExternalLink
                  href="https://wealthfolio.app/privacy"
                  className="text-muted-foreground hover:text-foreground underline underline-offset-2"
                />
              ),
            }}
          />
        </p>
      </footer>
    </div>
  );
}
