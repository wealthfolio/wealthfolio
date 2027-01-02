// useGlobalEventListener.ts
import {
  getAccounts,
  isTauri,
  listenAssetClassificationsChanged,
  listenBrokerSyncComplete,
  listenBrokerSyncError,
  listenBrokerSyncStart,
  listenDatabaseRestored,
  listenDeviceSyncPullComplete,
  listenMarketSyncComplete,
  listenMarketSyncError,
  listenMarketSyncStart,
  listenPortfolioUpdateComplete,
  listenGoalSummariesUpdated,
  listenPortfolioUpdateError,
  listenPortfolioUpdateStart,
  logger,
  updatePortfolio,
} from "@/adapters";
import { usePortfolioSyncOptional } from "@/context/portfolio-sync-context";
import {
  NewAccountsToast,
  type NewSyncedAccount,
} from "@/features/wealthfolio-connect/components/new-accounts-toast";
import {
  institutionName,
  isPendingReview,
  NEW_ACCOUNTS_TOAST_ID,
  newAccountsNotice,
  PENDING_RELINKS_TOAST_ID,
  REVIEW_ACCOUNTS_URL,
} from "@/features/wealthfolio-connect/lib/account-review";
import { useIsMobileViewport } from "@/hooks/use-platform";
import { entityImageRegistry } from "@/lib/entity-image-registry";
import { QueryKeys } from "@/lib/query-keys";
import {
  invalidateAfterAssetClassificationsChanged,
  invalidateAfterGoalSummariesUpdated,
  shouldInvalidateAfterPortfolioUpdate,
  type AssetClassificationsChangedPayload,
  type GoalSummariesUpdatedPayload,
} from "@/lib/query-invalidation";
import { useQueryClient } from "@tanstack/react-query";
import { createElement, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useLocation, useNavigate } from "react-router-dom";
import { toast } from "sonner";

const TOAST_IDS = {
  marketSyncStart: "market-sync-start",
  marketSyncError: "market-sync-error",
  portfolioUpdateStart: "portfolio-update-start",
  portfolioUpdateError: "portfolio-update-error",
  portfolioInvalidSnapshotError: "portfolio-invalid-snapshot-error",

  brokerSyncStart: "broker-sync-start",
  newAccounts: NEW_ACCOUNTS_TOAST_ID,
  pendingRelinks: PENDING_RELINKS_TOAST_ID,
} as const;

const POST_LOGIN_REQUIRED_LISTENERS = new Set([
  "broker-sync-start",
  "broker-sync-complete",
  "broker-sync-error",
]);

interface MarketSyncCompletePayload {
  failed_syncs?: [string, string][];
  skipped_reasons?: [string, string][];
  show_skipped_reasons?: boolean;
}

function getSyncFailures(payload?: MarketSyncCompletePayload | null): [string, string][] {
  return Array.isArray(payload?.failed_syncs) ? payload.failed_syncs : [];
}

function getSyncSkips(payload?: MarketSyncCompletePayload | null): [string, string][] {
  return Array.isArray(payload?.skipped_reasons) ? payload.skipped_reasons : [];
}

const useGlobalEventListener = () => {
  usePortfolioResumeCheck();
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const { pathname } = useLocation();
  const [areListenersReady, setAreListenersReady] = useState(false);
  const isTauriEnv = isTauri;
  const isMobileViewport = useIsMobileViewport();
  const syncContext = usePortfolioSyncOptional();

  // Use refs to avoid stale closures in event handlers
  const isMobileViewportRef = useRef(isMobileViewport);
  const syncContextRef = useRef(syncContext);
  const queryClientRef = useRef(queryClient);
  const navigateRef = useRef(navigate);
  const pathnameRef = useRef(pathname);
  // Accounts waiting for a review when the current broker sync started.
  const waitingAtSyncStartRef = useRef<Promise<NewSyncedAccount[]> | null>(null);
  // Pending relink provider account IDs already announced in this session so
  // background syncs do not repeatedly reopen the review screen or re-toast.
  const announcedPendingRelinksRef = useRef<Set<string>>(new Set());
  const translationRef = useRef(t);

  // Keep refs up to date
  useEffect(() => {
    isMobileViewportRef.current = isMobileViewport;
    syncContextRef.current = syncContext;
    queryClientRef.current = queryClient;
    navigateRef.current = navigate;
    pathnameRef.current = pathname;
    translationRef.current = t;
  });

  useEffect(() => {
    let isMounted = true;
    let cleanupFn: (() => void) | undefined;
    let portfolioUpdateRunning = false;
    let dayAdvanceRequested = false;
    setAreListenersReady(false);

    const handleMarketSyncStart = () => {
      if (isMobileViewportRef.current && syncContextRef.current) {
        syncContextRef.current.setMarketSyncing();
      } else {
        toast.loading(translationRef.current("common:globalEvents.syncingMarket"), {
          id: TOAST_IDS.marketSyncStart,
          duration: 3000,
        });
      }
    };

    const handleMarketSyncComplete = (event: { payload: MarketSyncCompletePayload | null }) => {
      const failed_syncs = getSyncFailures(event.payload);
      const skipped_reasons = getSyncSkips(event.payload);

      if (isMobileViewportRef.current && syncContextRef.current) {
        syncContextRef.current.setIdle();
      } else {
        toast.dismiss(TOAST_IDS.marketSyncStart);
      }

      // Show error toast on both mobile and desktop for failed syncs
      if (failed_syncs && failed_syncs.length > 0) {
        const count = failed_syncs.length;
        toast.error(translationRef.current("common:globalEvents.priceUpdateFailed", { count }), {
          id: TOAST_IDS.marketSyncError,
          duration: 10000,
          action: {
            label: translationRef.current("common:globalEvents.view"),
            onClick: () => navigateRef.current("/health"),
          },
        });
      }

      if (event.payload?.show_skipped_reasons && skipped_reasons.length > 0) {
        const count = skipped_reasons.length;
        const reasons = [...new Set(skipped_reasons.map(([, reason]) => reason))];
        toast.warning(translationRef.current("common:globalEvents.priceUpdateSkipped", { count }), {
          id: "market-sync-skipped",
          description: reasons.slice(0, 2).join("; "),
          duration: 10000,
          action: {
            label: translationRef.current("common:globalEvents.view"),
            onClick: () => navigateRef.current("/health"),
          },
        });
      }
    };

    const handleMarketSyncError = (event: { payload: string }) => {
      const errorMsg = event.payload || translationRef.current("common:globalEvents.unknownError");
      if (isMobileViewportRef.current && syncContextRef.current) {
        syncContextRef.current.setIdle();
      } else {
        toast.dismiss(TOAST_IDS.marketSyncStart);
      }
      toast.error(translationRef.current("common:globalEvents.marketSyncFailed"), {
        id: TOAST_IDS.marketSyncError,
        description: translationRef.current("common:globalEvents.errorTryAgainLater", {
          error: errorMsg.replace(/[.\s]+$/u, ""),
        }),
        duration: 10000,
      });
      logger.error("Market sync error: " + errorMsg);
    };

    const handlePortfolioUpdateStart = () => {
      portfolioUpdateRunning = true;
      if (isMobileViewportRef.current && syncContextRef.current) {
        syncContextRef.current.setPortfolioCalculating();
      } else {
        toast.loading(
          translationRef.current("common:globalEvents.calculatingPortfolioPerformance"),
          {
            id: TOAST_IDS.portfolioUpdateStart,
            duration: 2000,
          },
        );
      }
    };

    const handlePortfolioUpdateError = (error: unknown) => {
      portfolioUpdateRunning = false;
      const errorMessage =
        typeof error === "string"
          ? error
          : error && typeof error === "object" && "message" in error
            ? String(error.message)
            : translationRef.current("common:globalEvents.unknownPortfolioUpdateError");
      const errorCode =
        error && typeof error === "object" && "code" in error ? String(error.code) : undefined;
      const invalidSnapshotDate =
        errorCode === "INVALID_SNAPSHOT_DATE" || errorMessage.includes("INVALID_SNAPSHOT_DATE");
      if (isMobileViewportRef.current && syncContextRef.current) {
        syncContextRef.current.setIdle();
      } else {
        toast.dismiss(TOAST_IDS.portfolioUpdateStart);
      }
      toast.error(
        invalidSnapshotDate
          ? translationRef.current("account:snapshot.invalid_date_update_failed")
          : translationRef.current("common:globalEvents.portfolioUpdateFailed"),
        {
          id: invalidSnapshotDate
            ? TOAST_IDS.portfolioInvalidSnapshotError
            : TOAST_IDS.portfolioUpdateError,
          description: invalidSnapshotDate
            ? translationRef.current("account:snapshot.invalid_date_update_desc")
            : translationRef.current("common:globalEvents.portfolioUpdateFailedDescription"),
          action: invalidSnapshotDate
            ? {
                label: translationRef.current("account:snapshot.review_health"),
                onClick: () => navigateRef.current("/health"),
              }
            : undefined,
          style: invalidSnapshotDate
            ? {
                display: "grid",
                gridTemplateColumns: "16px minmax(0, 1fr)",
                alignItems: "start",
                columnGap: "12px",
                rowGap: "12px",
              }
            : undefined,
          actionButtonStyle: invalidSnapshotDate
            ? {
                gridColumn: 2,
                gridRow: 2,
                margin: 0,
                marginLeft: "auto",
              }
            : undefined,
          duration: invalidSnapshotDate ? 10000 : 5000,
        },
      );
      logger.error("Portfolio Update Error: " + errorMessage);
    };

    const handlePortfolioUpdateComplete = () => {
      portfolioUpdateRunning = false;
      dayAdvanceRequested = false;
      if (isMobileViewportRef.current && syncContextRef.current) {
        syncContextRef.current.setIdle();
      } else {
        toast.dismiss(TOAST_IDS.portfolioUpdateStart);
      }
      // Invalidation reuses an in-flight first read. Discard it first so a late
      // pending response cannot swallow the only post-calculation refresh.
      void queryClientRef.current.cancelQueries({
        fetchStatus: "fetching",
        predicate: (query) =>
          query.meta?.accountPerformance === true && query.state.data === undefined,
      });
      queryClientRef.current.invalidateQueries({
        predicate: (query) => shouldInvalidateAfterPortfolioUpdate(query.queryKey),
      });
    };

    const handleDeviceSyncPullComplete = () => {
      queryClientRef.current.invalidateQueries({
        predicate: (query) => shouldInvalidateAfterPortfolioUpdate(query.queryKey),
      });
    };

    const handleDatabaseRestored = () => {
      entityImageRegistry.reset();
      queryClientRef.current.invalidateQueries();
      toast.success(translationRef.current("common:globalEvents.databaseRestored"), {
        description: translationRef.current("common:globalEvents.databaseRestoredDescription"),
      });
    };

    const handleAssetClassificationsChanged = (event: {
      payload: AssetClassificationsChangedPayload | null;
    }) => {
      invalidateAfterAssetClassificationsChanged(queryClientRef.current, event.payload);
    };

    // Synced accounts waiting for a review, read fresh from the backend.
    const fetchAccountsToReview = async (): Promise<NewSyncedAccount[]> => {
      const accounts = await queryClientRef.current.fetchQuery({
        queryKey: [QueryKeys.ACCOUNTS, false],
        queryFn: () => getAccounts(false),
        // Cached accounts would hide the ones this run created.
        staleTime: 0,
      });
      return accounts
        .filter((account) => account.providerAccountId && isPendingReview(account))
        .map((account) => ({
          localAccountId: account.id,
          institutionName: institutionName(account),
        }));
    };

    const handleBrokerSyncStart = () => {
      toast.loading(translationRef.current("connect:sync.syncingBrokerData"), {
        id: TOAST_IDS.brokerSyncStart,
      });
      // What was waiting before this run, so a failed run can tell what it added.
      const waiting = fetchAccountsToReview();
      waiting.catch(() => undefined);
      waitingAtSyncStartRef.current = waiting;
    };

    // Tells the user about synced accounts waiting for a review. On a Connect page the
    // user is waiting for the sync, so the review opens, but only when this run created
    // accounts: ones left for later must not reopen it on every sync. Elsewhere a toast
    // leaves the user where they are.
    const announceNewAccounts = (accounts: NewSyncedAccount[], createdByThisRun: boolean) => {
      const openReview = () => {
        toast.dismiss(TOAST_IDS.newAccounts);
        navigateRef.current(REVIEW_ACCOUNTS_URL);
      };
      const notice = newAccountsNotice(pathnameRef.current);
      if (notice === "none") return;
      if (notice === "open" && createdByThisRun) {
        openReview();
        return;
      }
      toast.custom(
        () =>
          createElement(NewAccountsToast, {
            accounts,
            onReview: openReview,
            onDismiss: () => toast.dismiss(TOAST_IDS.newAccounts),
          }),
        // Stays until the user reviews or closes it.
        { id: TOAST_IDS.newAccounts, duration: Infinity },
      );
    };

    const handleBrokerSyncComplete = (event: {
      payload: {
        success: boolean;
        message: string;
        accountsSynced?: {
          created: number;
          updated: number;
          skipped: number;
          pendingRelinks?: { providerAccountId: string; name: string }[];
        };
        activitiesSynced?: { activitiesUpserted: number; assetsInserted: number };
        holdingsSynced?: {
          accountsSynced: number;
          snapshotsUpserted: number;
          positionsUpserted: number;
          assetsInserted: number;
          newAssetIds: string[];
        };
        newAccounts?: {
          localAccountId: string;
          providerAccountId: string;
          defaultName: string;
          currency: string;
          institutionName?: string;
        }[];
      };
    }) => {
      // The run is over; its start snapshot must not serve a later error.
      waitingAtSyncStartRef.current = null;
      const { success, message, accountsSynced, activitiesSynced, holdingsSynced, newAccounts } =
        event.payload || {
          success: false,
          message: translationRef.current("common:globalEvents.unknownError"),
        };

      // Dismiss the loading toast
      toast.dismiss(TOAST_IDS.brokerSyncStart);

      // Invalidate queries that could be affected by sync
      queryClientRef.current.invalidateQueries();

      if (success) {
        const pendingRelinks = accountsSynced?.pendingRelinks ?? [];
        if (pendingRelinks.length === 0) {
          toast.dismiss(TOAST_IDS.pendingRelinks);
        }
        const activePendingIds = new Set(pendingRelinks.map((item) => item.providerAccountId));
        for (const id of [...announcedPendingRelinksRef.current]) {
          if (!activePendingIds.has(id)) {
            announcedPendingRelinksRef.current.delete(id);
          }
        }
        const newlySeenPendingRelinks = pendingRelinks.filter(
          (item) => !announcedPendingRelinksRef.current.has(item.providerAccountId),
        );
        for (const item of newlySeenPendingRelinks) {
          announcedPendingRelinksRef.current.add(item.providerAccountId);
        }

        if (newAccounts && newAccounts.length > 0) {
          announceNewAccounts(newAccounts, (accountsSynced?.created ?? 0) > 0);
        } else if (newlySeenPendingRelinks.length > 0) {
          const notice = newAccountsNotice(pathnameRef.current);
          if (notice === "open") {
            navigateRef.current(REVIEW_ACCOUNTS_URL);
          } else if (notice === "toast") {
            toast.info(
              translationRef.current("connect:relink.attentionTitle", {
                count: pendingRelinks.length,
              }),
              {
                id: TOAST_IDS.pendingRelinks,
                description: translationRef.current("connect:relink.attentionDescription", {
                  count: pendingRelinks.length,
                }),
                duration: Infinity,
                action: {
                  label: translationRef.current("connect:setup.reviewAccounts"),
                  onClick: () => {
                    toast.dismiss(TOAST_IDS.pendingRelinks);
                    navigateRef.current(REVIEW_ACCOUNTS_URL);
                  },
                },
              },
            );
          }
        } else {
          // Build description with key numbers
          const accountsCreated = accountsSynced?.created ?? 0;
          const accountsUpdated = accountsSynced?.updated ?? 0;
          const activities = activitiesSynced?.activitiesUpserted ?? 0;
          const activityAssets = activitiesSynced?.assetsInserted ?? 0;
          const positions = holdingsSynced?.positionsUpserted ?? 0;
          const holdingsAccounts = holdingsSynced?.accountsSynced ?? 0;
          const holdingsAssets = holdingsSynced?.assetsInserted ?? 0;
          const totalNewAssets = activityAssets + holdingsAssets;

          const hasChanges =
            accountsCreated > 0 ||
            accountsUpdated > 0 ||
            activities > 0 ||
            totalNewAssets > 0 ||
            positions > 0;

          let description: string;
          if (hasChanges) {
            const parts: string[] = [];
            if (accountsCreated > 0) {
              parts.push(
                translationRef.current("common:globalEvents.newAccounts", {
                  count: accountsCreated,
                }),
              );
            }
            if (accountsUpdated > 0) {
              parts.push(
                translationRef.current("common:globalEvents.accountsUpdated", {
                  count: accountsUpdated,
                }),
              );
            }
            if (activities > 0) {
              parts.push(
                translationRef.current("common:globalEvents.activities", { count: activities }),
              );
            }
            if (positions > 0) {
              parts.push(
                translationRef.current("common:globalEvents.positions", {
                  count: positions,
                  accounts: holdingsAccounts,
                }),
              );
            }
            if (totalNewAssets > 0) {
              parts.push(
                translationRef.current("common:globalEvents.newAssets", { count: totalNewAssets }),
              );
            }
            description = parts.join(" · ");
          } else {
            description = translationRef.current("common:globalEvents.everythingUpToDate");
          }

          toast.success(translationRef.current("common:globalEvents.brokerSyncComplete"), {
            description,
            duration: 5000,
          });
        }
      } else {
        toast.error(translationRef.current("common:globalEvents.brokerSyncFailed"), {
          description: translationRef.current("common:globalEvents.brokerSyncFailedDescription"),
          duration: 10000,
        });
        logger.error("Broker sync failed: " + message);
      }
    };

    const handleBrokerSyncError = (event: {
      payload: { error: string; newAccounts?: NewSyncedAccount[] };
    }) => {
      const { error, newAccounts } = event.payload || {
        error: translationRef.current("common:globalEvents.unknownError"),
      };
      // Dismiss the loading toast
      toast.dismiss(TOAST_IDS.brokerSyncStart);
      // Sync could have discovered pending relinks before failing on a later phase.
      void queryClientRef.current.invalidateQueries({
        queryKey: [QueryKeys.BROKER_RELINK_CANDIDATES],
      });
      toast.error(translationRef.current("common:globalEvents.brokerSyncFailed"), {
        description: translationRef.current("common:globalEvents.brokerSyncFailedDescription"),
        duration: 10000,
      });
      logger.error("Broker sync error: " + error);

      // This run's snapshot only; an error without a start must not reuse an older one.
      const waitingAtStart = waitingAtSyncStartRef.current;
      waitingAtSyncStartRef.current = null;
      // A run can create accounts and then fail on their data: they still need a review.
      if (newAccounts && newAccounts.length > 0) {
        queryClientRef.current.invalidateQueries();
        announceNewAccounts(newAccounts, true);
        return;
      }
      // A run that failed while creating accounts reports none: the accounts waiting
      // now that were not waiting when it started are the ones it created.
      if (!waitingAtStart) return;
      void (async () => {
        try {
          const before = new Set((await waitingAtStart).map((account) => account.localAccountId));
          const created = (await fetchAccountsToReview()).filter(
            (account) => !before.has(account.localAccountId),
          );
          if (created.length > 0) {
            // As above: what the run changed besides accounts, such as Spending, is stale too.
            queryClientRef.current.invalidateQueries();
            announceNewAccounts(created, true);
          }
        } catch {
          // The accounts stay marked and the Connect page lists them.
        }
      })();
    };

    const setupListeners = async () => {
      const listenerSetups: [name: string, setup: Promise<() => void>][] = [
        ["portfolio-update-start", listenPortfolioUpdateStart(handlePortfolioUpdateStart)],
        ["portfolio-update-complete", listenPortfolioUpdateComplete(handlePortfolioUpdateComplete)],
        [
          "portfolio-update-error",
          listenPortfolioUpdateError((event) => {
            handlePortfolioUpdateError(event.payload);
          }),
        ],
        ["market-sync-start", listenMarketSyncStart(handleMarketSyncStart)],
        ["market-sync-complete", listenMarketSyncComplete(handleMarketSyncComplete)],
        ["market-sync-error", listenMarketSyncError(handleMarketSyncError)],
        [
          "asset-classifications-changed",
          listenAssetClassificationsChanged(handleAssetClassificationsChanged),
        ],
        [
          "goal-summaries-updated",
          listenGoalSummariesUpdated<GoalSummariesUpdatedPayload>((event) => {
            invalidateAfterGoalSummariesUpdated(queryClientRef.current, event.payload);
          }),
        ],
        ["database-restored", listenDatabaseRestored(handleDatabaseRestored)],
        ["device-sync-pull-complete", listenDeviceSyncPullComplete(handleDeviceSyncPullComplete)],
        ["broker-sync-start", listenBrokerSyncStart(handleBrokerSyncStart)],
        ["broker-sync-complete", listenBrokerSyncComplete(handleBrokerSyncComplete)],
        ["broker-sync-error", listenBrokerSyncError(handleBrokerSyncError)],
      ];

      const results = await Promise.allSettled(listenerSetups.map(([, setup]) => setup));
      const cleanupFns: (() => void)[] = [];
      const readyListeners = new Set<string>();

      results.forEach((result, index) => {
        const name = listenerSetups[index]?.[0] ?? "unknown";
        if (result.status === "fulfilled") {
          cleanupFns.push(result.value);
          readyListeners.add(name);
        } else {
          logger.error(`Failed to setup ${name} listener: ${String(result.reason)}`);
        }
      });

      const cleanup = () => {
        for (const unlisten of cleanupFns) {
          unlisten();
        }
      };

      // If unmounted while setting up, clean up immediately
      if (!isMounted) {
        cleanup();
        return;
      }

      const unsubscribeQueries = queryClientRef.current.getQueryCache().subscribe((event) => {
        if (event.type !== "updated" || event.action.type !== "success") return;
        const key = event.query.queryKey[0];
        if (
          key !== QueryKeys.HOLDINGS &&
          key !== QueryKeys.ASSET_HOLDINGS &&
          key !== QueryKeys.REALIZED_SALES
        )
          return;
        const data = event.query.state.data;
        if (!data || typeof data !== "object" || !("incompleteAccounts" in data)) return;
        const accounts = data.incompleteAccounts;
        if (
          !Array.isArray(accounts) ||
          !accounts.some(
            (account) =>
              account?.status === "pending" && account.reasonCode === "DAY_ADVANCE_PENDING",
          )
        )
          return;
        if (portfolioUpdateRunning || dayAdvanceRequested) return;
        dayAdvanceRequested = true;
        portfolioUpdateRunning = true;
        updatePortfolio().catch((error) => {
          portfolioUpdateRunning = false;
          logger.error("Failed to request the portfolio update: " + String(error));
        });
      });
      cleanupFn = () => {
        unsubscribeQueries();
        cleanup();
      };
      setAreListenersReady(
        Array.from(POST_LOGIN_REQUIRED_LISTENERS).every((name) => readyListeners.has(name)),
      );

      // Listeners are live: request the start-up portfolio update (market sync
      // plus a rebuild of whatever is stale). Its progress arrives through the
      // events registered above, so nothing is missed.
      portfolioUpdateRunning = true;
      updatePortfolio().catch((error) => {
        portfolioUpdateRunning = false;
        logger.error("Failed to request the portfolio update: " + String(error));
      });
      // Note: Update check is handled by useCheckUpdateOnStartup query in UpdateDialog
    };

    setupListeners().catch((error) => {
      logger.error("Failed to setup global event listeners: " + String(error));
    });

    return () => {
      isMounted = false;
      setAreListenersReady(false);
      toast.dismiss(TOAST_IDS.brokerSyncStart);
      cleanupFn?.();
    };
  }, [isTauriEnv]); // Only re-run if isTauriEnv changes (which it won't)

  return areListenersReady;
};

/** Hidden this long (a suspended phone, a laptop lid) means market data and
 *  the day may have moved: ask the backend for a portfolio update on return. */
const RESUME_CHECK_AFTER_MS = 5 * 60 * 1000;

export function usePortfolioResumeCheck() {
  useEffect(() => {
    let hiddenAt: number | null = null;
    const onVisibilityChange = () => {
      if (document.visibilityState === "hidden") {
        hiddenAt = Date.now();
        return;
      }
      const hiddenFor = hiddenAt === null ? 0 : Date.now() - hiddenAt;
      hiddenAt = null;
      if (hiddenFor >= RESUME_CHECK_AFTER_MS) {
        updatePortfolio().catch((error) => {
          logger.error("Failed to request the portfolio update: " + String(error));
        });
      }
    };
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => document.removeEventListener("visibilitychange", onVisibilityChange);
  }, []);
}

export default useGlobalEventListener;
