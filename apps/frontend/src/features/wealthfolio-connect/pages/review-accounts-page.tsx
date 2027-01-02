import { Page, PageContent, PageHeader } from "@/components/page";
import { useAccounts } from "@/hooks/use-accounts";
import { WEALTHFOLIO_CONNECT_PORTAL_URL } from "@/lib/constants";
import { QueryKeys } from "@/lib/query-keys";
import { useBackNavigation } from "@/pages/layouts/mobile-stack/use-mobile-stack";
import { useQuery } from "@tanstack/react-query";
import {
  Button,
  Empty,
  EmptyContent,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
  Icons,
} from "@wealthfolio/ui";
import type { TFunction } from "i18next";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useLocation, useNavigate } from "react-router-dom";
import { AccountReviewList, type ReviewListSummary } from "../components/account-review-list";
import { PortalLink } from "../components/portal-link";
import { useBrokerAccounts } from "../hooks/use-broker-accounts";
import {
  getBrokerUiState,
  shouldFetchBrokerInventory,
  useBrokerReadiness,
} from "../hooks/use-broker-readiness";
import { useBrokerRelinkCandidates } from "../hooks/use-broker-relink";
import { accountsToReview, REVIEW_ACCOUNTS_URL } from "../lib/account-review";
import { hasBrokerSync } from "../lib/plan-capabilities";
import { useWealthfolioConnect } from "../providers/wealthfolio-connect-provider";
import { getInstitutions, listBrokerConnections } from "../services/broker-service";

function getReviewPageHeader(
  {
    totalCount,
    readyCount,
    undecidedCount,
    hasRelinks,
    needsSetup,
  }: {
    totalCount: number;
    readyCount: number;
    undecidedCount: number;
    hasRelinks: boolean;
    needsSetup: boolean;
  },
  t: TFunction,
): { heading: string; description?: string } {
  if (totalCount === 0) {
    return { heading: t("connect:setup.reviewAccounts") };
  }
  if (undecidedCount > 0) {
    return {
      heading: t("connect:newAccounts.reviewTitle", { count: totalCount }),
      description:
        readyCount > 0
          ? t("connect:relink.subtitlePartial", { count: undecidedCount })
          : t("connect:relink.subtitleAllUndecided"),
    };
  }
  if (!hasRelinks && needsSetup) {
    return {
      heading: t("connect:newAccounts.title"),
      description: t("connect:newAccounts.description"),
    };
  }
  return {
    heading: t("connect:newAccounts.reviewTitle", { count: totalCount }),
    description: t("connect:newAccounts.reviewDescription"),
  };
}

/** The synced accounts and pending broker matches the user has not reviewed yet, on one page. */
export default function ReviewAccountsPage() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const goBack = useBackNavigation("/connect");
  const { pathname } = useLocation();
  // Linking imports history, so a save can outlast the visit. Phones keep this page mounted
  // behind other tabs, so being mounted does not mean the user is still here.
  const isShownRef = useRef(false);
  useEffect(() => {
    isShownRef.current = pathname === REVIEW_ACCOUNTS_URL;
    return () => {
      isShownRef.current = false;
    };
  }, [pathname]);
  const handleDone = useCallback(() => {
    if (isShownRef.current) goBack();
  }, [goBack]);
  const { isConnected, userInfo } = useWealthfolioConnect();
  const [liveSummary, setLiveSummary] = useState<ReviewListSummary | null>(null);

  // Include archived accounts so relink matching can link/reactivate archived targets,
  // while filtering active accounts below for the already-created review list.
  const {
    accounts: allLocalAccounts,
    isLoading: isLoadingAccounts,
    isError: isAccountsError,
    refetch: refetchAccounts,
  } = useAccounts({
    filterActive: false,
    includeArchived: true,
  });

  const brokerEnabled = isConnected && hasBrokerSync(userInfo);
  // Same query as the Connect page: logos and known limitations come with the connections.
  const brokerReadinessQuery = useBrokerReadiness({
    enabled: brokerEnabled,
  });
  const brokerUi = getBrokerUiState(brokerReadinessQuery);
  const { managedIn, canManageConnections } = brokerUi;
  const canFetchInventory = brokerEnabled && shouldFetchBrokerInventory(brokerReadinessQuery);

  const { data: connections } = useQuery({
    queryKey: [QueryKeys.BROKER_CONNECTIONS],
    queryFn: listBrokerConnections,
    enabled: canFetchInventory,
    staleTime: 30000,
  });
  const { data: brokerAccounts } = useBrokerAccounts({
    enabled: canFetchInventory,
  });
  const {
    data: pendingRelinks = [],
    isLoading: isLoadingRelinks,
    isError: isRelinksError,
    refetch: refetchRelinks,
  } = useBrokerRelinkCandidates({
    enabled: canFetchInventory,
  });

  // Broker sync stores each broker's logo locally, as the Accounts settings page shows it.
  const { data: platforms } = useQuery({
    queryKey: [QueryKeys.PLATFORMS],
    queryFn: getInstitutions,
  });

  const activeLocalAccounts = useMemo(
    () => allLocalAccounts.filter((account) => !account.isArchived),
    [allLocalAccounts],
  );
  const accounts = useMemo(() => accountsToReview(activeLocalAccounts), [activeLocalAccounts]);
  // Accounts with no tracking mode are not syncing yet; the others only need a look.
  const needsSetup = accounts.some((account) => account.trackingMode === "NOT_SET");

  const hasRows = accounts.length > 0 || pendingRelinks.length > 0;
  const isLoading = isLoadingAccounts || (canFetchInventory && isLoadingRelinks);
  const isError = isAccountsError || (canFetchInventory && isRelinksError);

  const handleSummaryChange = useCallback((next: ReviewListSummary) => {
    setLiveSummary((prev) =>
      prev &&
      prev.totalCount === next.totalCount &&
      prev.readyCount === next.readyCount &&
      prev.undecidedCount === next.undecidedCount
        ? prev
        : next,
    );
  }, []);

  const totalCount = hasRows
    ? (liveSummary?.totalCount ?? accounts.length + pendingRelinks.length)
    : 0;
  const readyCount = hasRows ? (liveSummary?.readyCount ?? accounts.length) : 0;
  const undecidedCount = hasRows ? (liveSummary?.undecidedCount ?? 0) : 0;

  const { heading, description } = getReviewPageHeader(
    {
      totalCount,
      readyCount,
      undecidedCount,
      hasRelinks: pendingRelinks.length > 0,
      needsSetup,
    },
    t,
  );

  return (
    <Page>
      <PageHeader
        heading={heading}
        text={description}
        onBack={goBack}
        actions={
          managedIn === "app" ? (
            <Button variant="outline" size="sm" onClick={() => navigate("/settings/connect")}>
              {t("connect:connections.manage")}
            </Button>
          ) : managedIn === "website" ? (
            <PortalLink
              href={`${WEALTHFOLIO_CONNECT_PORTAL_URL}/connections`}
              label={t("connect:connections.manage")}
            />
          ) : undefined
        }
      />
      <PageContent>
        <div className="mx-auto max-w-3xl pt-4 pb-8 sm:pt-6">
          {hasRows ? (
            <AccountReviewList
              accounts={accounts}
              pendingRelinks={pendingRelinks}
              localAccounts={allLocalAccounts}
              brokerAccounts={brokerAccounts}
              connections={connections}
              platforms={platforms}
              canManageConnections={canManageConnections}
              onDone={handleDone}
              onDismiss={goBack}
              onSummaryChange={handleSummaryChange}
            />
          ) : isError ? (
            // An empty list after a failed read says nothing about what waits for review.
            <Empty>
              <EmptyHeader>
                <EmptyMedia variant="icon">
                  <Icons.AlertTriangle />
                </EmptyMedia>
                <EmptyTitle>{t("connect:newAccounts.loadFailed")}</EmptyTitle>
              </EmptyHeader>
              <EmptyContent>
                <Button
                  variant="outline"
                  onClick={() => {
                    void refetchAccounts();
                    if (canFetchInventory) void refetchRelinks();
                  }}
                >
                  {t("common:retry")}
                </Button>
              </EmptyContent>
            </Empty>
          ) : (
            !isLoading && (
              <p className="text-muted-foreground py-12 text-center text-sm">
                {t("connect:newAccounts.nothingToReview")}
              </p>
            )
          )}
        </div>
      </PageContent>
    </Page>
  );
}
