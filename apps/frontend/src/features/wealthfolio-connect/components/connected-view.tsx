import { bindDeviceSigningKey, enableDeviceSync, openUrlInBrowser } from "@/adapters";
import { CloudBackupSummary } from "@/pages/settings/exports/cloud-backup-card";
import { ExternalLink } from "@/components/external-link";
import { BankIcon } from "@phosphor-icons/react/dist/csr/Bank";
import { WalletIcon } from "@phosphor-icons/react/dist/csr/Wallet";
import { DeviceSyncSection } from "@/features/devices-sync";
import { backendError, backendErrorText } from "@/lib/backend-error";
import { WEALTHFOLIO_CONNECT_PORTAL_URL } from "@/lib/constants";
import { QueryKeys } from "@/lib/query-keys";
import { formatDate } from "@/lib/utils";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ActionConfirm, useDateFormatting, Spinner } from "@wealthfolio/ui";
import { Alert, AlertDescription, AlertTitle } from "@wealthfolio/ui/components/ui/alert";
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
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Skeleton } from "@wealthfolio/ui/components/ui/skeleton";
import { Switch } from "@wealthfolio/ui/components/ui/switch";
import { Tooltip, TooltipContent, TooltipTrigger } from "@wealthfolio/ui/components/ui/tooltip";
import { toast } from "@wealthfolio/ui/components/ui/use-toast";
import { useCallback, useRef, useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import {
  canStartInitialBrokerConnect,
  isBrokerReadinessBlocking,
  shouldShowLegacyBrokerPortalLinks,
  shouldUseInAppBrokerManagement,
  useBrokerReadiness,
  useCreateBrokerPortal,
  useEmergencyDisconnectAll,
  useRemoveBrokerConnection,
  useUpdateBrokerAccountPreferences,
} from "../hooks/use-broker-readiness";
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

  const lastSyncedText = lastSyncDate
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
    <div className="bg-muted/30 rounded-lg border p-3">
      <div className="flex items-start gap-3">
        {/* Logo */}
        <BrokerageLogo
          brokerage={connection?.brokerage}
          name={account.institution_name || account.name || "B"}
          className="mt-0.5"
        />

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
          {/* Row 2: institution · account number · shared */}
          <div className="text-muted-foreground flex flex-wrap items-center gap-x-1.5 text-xs">
            <span className="truncate">{account.institution_name}</span>
            {account.number && (
              <>
                <span className="shrink-0 opacity-40">·</span>
                <span className="shrink-0">{maskAccountNumber(account.number)}</span>
              </>
            )}
            {account.shared_with_household && (
              <>
                <span className="shrink-0 opacity-40">·</span>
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
  isLoading: boolean;
  onRefresh: () => void;
  isRefreshing: boolean;
  useInAppManagement?: boolean;
  showLegacyPortalLinks?: boolean;
  canConnectBroker?: boolean;
  canManageConnections?: boolean;
  isCreatingPortal?: boolean;
  removingAuthorizationId?: string | null;
  onConnectBroker?: () => void;
  onReconnectBroker?: (authorizationId: string) => void;
  onDisconnectBroker?: (authorizationId: string) => Promise<void>;
}

function BrokerConnectionsCard({
  connections,
  isLoading,
  onRefresh,
  isRefreshing,
  useInAppManagement = false,
  showLegacyPortalLinks = false,
  canConnectBroker = true,
  canManageConnections = true,
  isCreatingPortal = false,
  removingAuthorizationId = null,
  onConnectBroker,
  onReconnectBroker,
  onDisconnectBroker,
}: BrokerConnectionsCardProps) {
  const { t } = useTranslation();
  return (
    <Card>
      <CardContent className="p-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <div className="bg-muted flex h-8 w-8 shrink-0 items-center justify-center rounded-lg">
              <BankIcon weight="duotone" className="text-muted-foreground h-4 w-4" />
            </div>
            <h3 className="text-base font-semibold">{t("connect:connections.title")}</h3>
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
            {useInAppManagement && onConnectBroker ? (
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
            ) : showLegacyPortalLinks ? (
              <PortalLink
                href={`${WEALTHFOLIO_CONNECT_PORTAL_URL}/connections`}
                label={t("connect:connections.manage")}
              />
            ) : null}
          </div>
        </div>

        <div className="mt-4 space-y-2">
          {isLoading ? (
            <>
              <BrokerConnectionSkeleton />
              <BrokerConnectionSkeleton />
            </>
          ) : connections.length === 0 ? (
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
                  onClick={() => openUrlInBrowser(`${WEALTHFOLIO_CONNECT_PORTAL_URL}/connections`)}
                  title={t("connect:opensInBrowser")}
                >
                  <Icons.Plus className="h-4 w-4" />
                  {t("connect:connections.connectBroker")}
                  <Icons.ExternalLink className="size-4" aria-hidden="true" />
                </Button>
              ) : null}
            </div>
          ) : (
            connections.map((connection) => {
              const brokerageName =
                connection.brokerage?.display_name ??
                connection.brokerage?.name ??
                t("connect:connections.unknownBroker");
              const isConnected = connection.status === "connected" && !connection.disabled;
              const isRemovingThis = removingAuthorizationId === connection.id;

              return (
                <div
                  key={connection.id}
                  className="bg-muted/30 flex flex-wrap items-center gap-3 rounded-lg border p-3"
                >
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
                    <div className="flex shrink-0 items-center gap-1.5">
                      <Button
                        size="sm"
                        variant="outline"
                        onClick={() => onReconnectBroker(connection.id)}
                        disabled={isCreatingPortal || isRemovingThis || !canManageConnections}
                      >
                        {t("connect:connections.reconnect")}
                      </Button>
                      <ActionConfirm
                        handleConfirm={() => void onDisconnectBroker(connection.id)}
                        isPending={isRemovingThis}
                        confirmTitle={t("connect:connections.disconnectTitle", {
                          name: brokerageName,
                        })}
                        confirmMessage={t("connect:connections.disconnectMessage", {
                          name: brokerageName,
                        })}
                        confirmButtonText={t("connect:connections.disconnect")}
                        pendingText={t("connect:connections.disconnecting")}
                        cancelButtonText={t("common:cancel")}
                        confirmButtonVariant="destructive"
                        button={
                          <Button
                            size="sm"
                            variant="ghost"
                            className="text-destructive hover:text-destructive"
                            disabled={isRemovingThis || !canManageConnections}
                          >
                            {isRemovingThis ? (
                              <Spinner className="h-3.5 w-3.5" />
                            ) : (
                              t("connect:connections.disconnect")
                            )}
                          </Button>
                        }
                      />
                    </div>
                  )}
                </div>
              );
            })
          )}
        </div>
      </CardContent>
    </Card>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Main Component
// ─────────────────────────────────────────────────────────────────────────────

export function ConnectedView() {
  const { t } = useTranslation();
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
  const brokerReadiness = brokerReadinessQuery.data;
  const brokerStatus = brokerReadiness?.status ?? null;
  const useInAppBrokerManagement = shouldUseInAppBrokerManagement(brokerStatus);
  const showLegacyPortalLinks = shouldShowLegacyBrokerPortalLinks(brokerStatus);
  const isDeletionActive =
    brokerStatus?.deletion_status === "pending" ||
    brokerStatus?.deletion_status === "requested" ||
    brokerStatus?.deletion_status === "failed";
  const canUseSignedBrokerOps =
    !isBrokerReadinessBlocking(brokerReadiness?.readiness) && !isDeletionActive;
  const canConnectBroker = canStartInitialBrokerConnect(brokerReadiness);
  const showEmergencyDisconnect = !!(
    brokerStatus &&
    (brokerStatus.active_connection_count > 0 ||
      brokerStatus.vault_schema_version >= 1 ||
      brokerStatus.deletion_status === "failed") &&
    brokerStatus.deletion_status !== "pending" &&
    brokerStatus.deletion_status !== "requested"
  );

  // Hooks - only fetch broker connections and accounts if user has broker sync
  const connectionsQuery = useBrokerConnections(showBrokerSync);
  const accountsQuery = useBrokerAccountsQuery(showBrokerSync);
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
    if (brokerReadiness?.readiness.state === "recent_auth_required") {
      setConfirmingReauthForConnect(true);
      return;
    }
    if (brokerReadiness?.readiness.state === "trust_required") {
      const ready = await handleSetUpDeviceTrust();
      if (!ready) return;
    }
    createBrokerPortalMutation.mutate(undefined);
  }, [brokerReadiness?.readiness.state, createBrokerPortalMutation, handleSetUpDeviceTrust]);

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

      {/* Broker security readiness & deletion status banner */}
      {!isServiceUnavailable && (
        <BrokerReadinessBanner
          readinessResponse={brokerReadiness}
          isReadinessError={brokerReadinessQuery.isError}
          onRetryReadiness={() => void brokerReadinessQuery.refetch()}
          isRetryingReadiness={brokerReadinessQuery.isFetching}
          onSetUpDeviceTrust={() => void handleSetUpDeviceTrust()}
          isSettingUpTrust={isSettingUpTrust}
          onRequestReauth={handleSignOut}
          isRequestingReauth={isSigningOut}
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

      {/* Broker Connections Card - Only show if user has broker sync */}
      <CloudBackupSummary />
      {showBrokerSync && (
        <BrokerConnectionsCard
          connections={connections}
          isLoading={isLoadingConnections}
          onRefresh={() => {
            void connectionsQuery.refetch();
            void brokerReadinessQuery.refetch();
          }}
          isRefreshing={connectionsQuery.isFetching || brokerReadinessQuery.isFetching}
          useInAppManagement={useInAppBrokerManagement}
          showLegacyPortalLinks={showLegacyPortalLinks}
          canConnectBroker={canConnectBroker}
          canManageConnections={canUseSignedBrokerOps}
          isCreatingPortal={createBrokerPortalMutation.isPending || isSettingUpTrust}
          removingAuthorizationId={removingAuthorizationId}
          onConnectBroker={() => void handleConnectBroker()}
          onReconnectBroker={handleReconnectBroker}
          onDisconnectBroker={handleDisconnectBroker}
        />
      )}

      {/* Accounts Card - Only show if user has broker sync */}
      {showBrokerSync && (
        <Card>
          <CardContent className="p-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <div className="bg-muted flex h-8 w-8 shrink-0 items-center justify-center rounded-lg">
                  <WalletIcon weight="duotone" className="text-muted-foreground h-4 w-4" />
                </div>
                <h3 className="text-base font-semibold">{t("connect:accounts.title")}</h3>
              </div>
              <div className="flex items-center gap-1">
                <Button
                  variant="outline"
                  size="sm"
                  onClick={() => syncToLocalMutation.mutate()}
                  disabled={isSyncing || accountsQuery.isFetching}
                >
                  <Icons.CloudSync2 className={`h-4 w-4 ${isSyncing ? "animate-pulse" : ""}`} />
                  {t("connect:sync.syncNow")}
                </Button>
                {showLegacyPortalLinks && (
                  <PortalLink
                    href={`${WEALTHFOLIO_CONNECT_PORTAL_URL}/accounts`}
                    label={t("connect:accounts.manage")}
                  />
                )}
              </div>
            </div>

            <div className="mt-4">
              {isLoadingAccounts || isLoadingConnections ? (
                <div className="space-y-2">
                  <BrokerConnectionSkeleton />
                  <BrokerConnectionSkeleton />
                </div>
              ) : brokerAccounts.length === 0 ? (
                <div className="flex flex-col items-center justify-center py-6 text-center">
                  <p className="text-muted-foreground text-sm">
                    {t("connect:accounts.emptyTitle")}
                  </p>
                  <p className="text-muted-foreground mt-1 max-w-xs text-xs">
                    {t("connect:accounts.emptyDescription")}
                  </p>
                </div>
              ) : (
                <div className="space-y-2">
                  {brokerAccounts.map((account) => (
                    <BrokerAccountCard
                      key={account.id}
                      account={account}
                      connections={connections}
                      useInAppManagement={useInAppBrokerManagement}
                      canToggleSync={canUseSignedBrokerOps}
                      isUpdatingSync={updatingAccountId === account.id}
                      onToggleSync={(accountId, authorizationId, syncEnabled) =>
                        void handleToggleAccountSync(accountId, authorizationId, syncEnabled)
                      }
                    />
                  ))}
                </div>
              )}
            </div>
          </CardContent>
        </Card>
      )}

      {/* Device Sync Section - Only show if user has an active subscription */}
      {hasSubscription && (
        <div ref={deviceSyncRef}>
          <DeviceSyncSection />
        </div>
      )}

      {/* Emergency Disconnect All Brokerages — available even when subscription expired or untrusted */}
      {!isServiceUnavailable && showEmergencyDisconnect && (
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
