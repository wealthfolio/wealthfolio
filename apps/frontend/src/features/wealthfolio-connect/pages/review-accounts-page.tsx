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
import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router-dom";
import { AccountReviewList } from "../components/account-review-list";
import { PortalLink } from "../components/portal-link";
import { accountsToReview } from "../lib/account-review";
import {
  shouldShowLegacyBrokerPortalLinks,
  shouldUseInAppBrokerManagement,
  useBrokerReadiness,
} from "../hooks/use-broker-readiness";
import { hasBrokerSync } from "../lib/plan-capabilities";
import { useWealthfolioConnect } from "../providers/wealthfolio-connect-provider";
import { getInstitutions, listBrokerConnections } from "../services/broker-service";

/** The synced accounts the user has not reviewed yet, on one page. */
export default function ReviewAccountsPage() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const goBack = useBackNavigation("/connect");
  const { isConnected, userInfo } = useWealthfolioConnect();
  const {
    accounts: localAccounts,
    isLoading,
    isError,
    refetch,
  } = useAccounts({
    filterActive: false,
    includeArchived: false,
  });
  // Same query as the Connect page: logos and known limitations come with the connections.
  const brokerReadinessQuery = useBrokerReadiness({
    enabled: isConnected && hasBrokerSync(userInfo),
  });
  const brokerStatus = brokerReadinessQuery.data?.status ?? null;
  const useInAppManagement = shouldUseInAppBrokerManagement(brokerStatus);
  const showLegacyPortalLinks = shouldShowLegacyBrokerPortalLinks(brokerStatus);
  const { data: connections } = useQuery({
    queryKey: [QueryKeys.BROKER_CONNECTIONS],
    queryFn: listBrokerConnections,
    enabled: isConnected && hasBrokerSync(userInfo),
    staleTime: 30000,
  });
  // Broker sync stores each broker's logo locally, as the Accounts settings page shows it.
  const { data: platforms } = useQuery({
    queryKey: [QueryKeys.PLATFORMS],
    queryFn: getInstitutions,
  });
  const accounts = useMemo(() => accountsToReview(localAccounts), [localAccounts]);
  // Accounts with no tracking mode are not syncing yet; the others only need a look.
  const needsSetup = accounts.some((account) => account.trackingMode === "NOT_SET");

  return (
    <Page>
      <PageHeader
        heading={
          accounts.length === 0
            ? t("connect:setup.reviewAccounts")
            : needsSetup
              ? t("connect:newAccounts.title")
              : t("connect:newAccounts.reviewTitle", { count: accounts.length })
        }
        text={
          accounts.length === 0
            ? undefined
            : needsSetup
              ? t("connect:newAccounts.description")
              : t("connect:newAccounts.reviewDescription")
        }
        onBack={goBack}
        actions={
          useInAppManagement ? (
            <Button variant="outline" size="sm" onClick={() => navigate("/settings/connect")}>
              {t("connect:connections.manage")}
            </Button>
          ) : showLegacyPortalLinks ? (
            <PortalLink
              href={`${WEALTHFOLIO_CONNECT_PORTAL_URL}/connections`}
              label={t("connect:connections.manage")}
            />
          ) : undefined
        }
      />
      <PageContent>
        <div className="mx-auto max-w-3xl pt-4 pb-8 sm:pt-6">
          {accounts.length > 0 ? (
            <AccountReviewList
              accounts={accounts}
              connections={connections}
              platforms={platforms}
              onDone={goBack}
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
                <Button variant="outline" onClick={() => void refetch()}>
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
