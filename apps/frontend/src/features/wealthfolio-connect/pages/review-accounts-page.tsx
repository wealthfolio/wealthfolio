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
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router-dom";
import { toast } from "sonner";
import { AccountRelinkList, type ResolvedRelinkEntry } from "../components/account-relink-list";
import { AccountReviewList } from "../components/account-review-list";
import { PortalLink } from "../components/portal-link";
import {
  getBrokerUiState,
  shouldFetchBrokerInventory,
  useBrokerReadiness,
} from "../hooks/use-broker-readiness";
import { useBrokerRelinkCandidates } from "../hooks/use-broker-relink";
import { useBrokerAccounts } from "../hooks/use-broker-accounts";
import { accountsToReview, PENDING_RELINKS_TOAST_ID } from "../lib/account-review";
import { hasBrokerSync } from "../lib/plan-capabilities";
import { useWealthfolioConnect } from "../providers/wealthfolio-connect-provider";
import { getInstitutions, listBrokerConnections } from "../services/broker-service";

function getReviewPageHeader(
  {
    pendingRelinkCount,
    resolvedRelinkCount,
    reviewAccountCount,
    needsSetup,
  }: {
    pendingRelinkCount: number;
    resolvedRelinkCount: number;
    reviewAccountCount: number;
    needsSetup: boolean;
  },
  t: TFunction,
): { heading: string; description?: string } {
  if (pendingRelinkCount > 0) {
    return {
      heading:
        reviewAccountCount > 0
          ? t("connect:setup.reviewAccounts")
          : t("connect:relink.pageTitle", { count: pendingRelinkCount }),
      description: t("connect:relink.pageDescription"),
    };
  }
  if (reviewAccountCount > 0) {
    return {
      heading: needsSetup
        ? t("connect:newAccounts.title")
        : t("connect:newAccounts.reviewTitle", { count: reviewAccountCount }),
      description: needsSetup
        ? t("connect:newAccounts.description")
        : t("connect:newAccounts.reviewDescription"),
    };
  }
  return {
    heading:
      resolvedRelinkCount > 0
        ? t("connect:relink.allResolvedTitle")
        : t("connect:setup.reviewAccounts"),
  };
}

/** The synced accounts and pending broker relinks the user has not reviewed yet, on one page. */
export default function ReviewAccountsPage() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const goBack = useBackNavigation("/connect");
  const { isConnected, userInfo } = useWealthfolioConnect();
  const [resolvedRelinks, setResolvedRelinks] = useState<ResolvedRelinkEntry[]>([]);

  // Include archived accounts so relink matching can link/reactivate archived targets,
  // while filtering active accounts below for the new-accounts review list.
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
    data: pendingRelinksData = [],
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

  const resolvedIds = useMemo(
    () => new Set(resolvedRelinks.map((entry) => entry.pending.providerAccountId)),
    [resolvedRelinks],
  );
  const pendingRelinks = useMemo(
    () => pendingRelinksData.filter((item) => !resolvedIds.has(item.providerAccountId)),
    [pendingRelinksData, resolvedIds],
  );

  const activeLocalAccounts = useMemo(
    () => allLocalAccounts.filter((account) => !account.isArchived),
    [allLocalAccounts],
  );
  const accounts = useMemo(() => accountsToReview(activeLocalAccounts), [activeLocalAccounts]);
  // Accounts with no tracking mode are not syncing yet; the others only need a look.
  const needsSetup = accounts.some((account) => account.trackingMode === "NOT_SET");

  const hasRelinkSection = pendingRelinks.length > 0 || resolvedRelinks.length > 0;
  const isLoading = isLoadingAccounts || (canFetchInventory && isLoadingRelinks);
  const isError = isAccountsError || (canFetchInventory && isRelinksError);

  const { heading, description } = getReviewPageHeader(
    {
      pendingRelinkCount: pendingRelinks.length,
      resolvedRelinkCount: resolvedRelinks.length,
      reviewAccountCount: accounts.length,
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
        <div className="mx-auto max-w-3xl space-y-6 pt-4 pb-8 sm:pt-6">
          {hasRelinkSection && (
            <AccountRelinkList
              pendingRelinks={pendingRelinks}
              localAccounts={allLocalAccounts}
              brokerAccounts={brokerAccounts}
              connections={connections}
              platforms={platforms}
              canManageConnections={canManageConnections}
              resolvedEntries={resolvedRelinks}
              onResolved={(entry) => {
                const remainingCount = pendingRelinks.filter(
                  (item) => item.providerAccountId !== entry.pending.providerAccountId,
                ).length;
                if (remainingCount === 0) {
                  toast.dismiss(PENDING_RELINKS_TOAST_ID);
                }
                setResolvedRelinks((prev) => [
                  ...prev.filter(
                    (existing) =>
                      existing.pending.providerAccountId !== entry.pending.providerAccountId,
                  ),
                  entry,
                ]);
              }}
            />
          )}

          {accounts.length > 0 ? (
            <AccountReviewList
              accounts={accounts}
              connections={connections}
              platforms={platforms}
              onDone={pendingRelinks.length > 0 ? () => {} : goBack}
              onDismiss={goBack}
            />
          ) : pendingRelinks.length === 0 && resolvedRelinks.length > 0 ? (
            <div className="flex justify-end">
              <Button className="min-h-10 w-full sm:min-h-9 sm:w-auto" onClick={goBack}>
                {t("common:finish")}
              </Button>
            </div>
          ) : !hasRelinkSection && isError ? (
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
            !hasRelinkSection &&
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
