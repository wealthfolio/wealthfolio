import { buttonVariants, useAmountFormatting } from "@wealthfolio/ui";
import { Badge } from "@wealthfolio/ui/components/ui/badge";
import { Card, CardContent } from "@wealthfolio/ui/components/ui/card";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import { HOUSEHOLD_SHARING_URL, useHouseholdSharedNetWorth } from "../hooks/use-household-sharing";

interface HouseholdSharingSummaryCardProps {
  enabled?: boolean;
}

export function HouseholdSharingSummaryCard({ enabled = true }: HouseholdSharingSummaryCardProps) {
  const { t } = useTranslation();
  const { formatAmount } = useAmountFormatting();
  const query = useHouseholdSharedNetWorth(enabled);
  const view = query.data;

  if (!enabled || query.isLoading || query.isError || !view) {
    return null;
  }

  const hasAnyGrants = view.outgoingGrants.length > 0 || view.incomingGrants.length > 0;
  // Hide cleanly when the feature flag is off or user is on a non-household plan with no grants.
  if (!view.enabled || (!view.eligiblePlan && !hasAnyGrants)) {
    return null;
  }

  const activeCount =
    view.outgoingGrants.filter((g) => g.state === "active").length +
    view.incomingGrants.filter((g) => g.state === "active").length;

  return (
    <Card data-testid="household-sharing-summary-card">
      <CardContent className="p-4">
        <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <div className="flex min-w-0 items-start gap-3">
            <div className="bg-muted flex h-9 w-9 shrink-0 items-center justify-center rounded-lg">
              <Icons.Users className="h-4 w-4" />
            </div>
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2">
                <h3 className="text-sm font-semibold">
                  {t("connect:householdSharing.summaryCard.title")}
                </h3>
                {activeCount > 0 && (
                  <Badge variant="secondary" className="text-2xs">
                    {t("connect:householdSharing.summaryCard.activeBadge")}
                  </Badge>
                )}
              </div>
              <p className="text-muted-foreground mt-0.5 text-xs">
                {view.totalSharedNetWorth !== null
                  ? t("connect:householdSharing.summaryCard.sharedNetWorthValue", {
                      amount: formatAmount(Number(view.totalSharedNetWorth), view.displayCurrency),
                    })
                  : t("connect:householdSharing.summaryCard.description")}
              </p>
            </div>
          </div>

          <Link
            to={HOUSEHOLD_SHARING_URL}
            className={buttonVariants({
              size: "sm",
              variant: "outline",
              className: "shrink-0 self-start sm:self-center",
            })}
          >
            {activeCount > 0
              ? t("connect:householdSharing.summaryCard.openButton")
              : t("connect:householdSharing.summaryCard.setUpButton")}
            <Icons.ChevronRight className="ms-1 h-4 w-4 rtl:rotate-180" />
          </Link>
        </div>
      </CardContent>
    </Card>
  );
}
