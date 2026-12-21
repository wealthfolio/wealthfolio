import { useAccounts } from "@/hooks/use-accounts";
import { QueryKeys } from "@/lib/query-keys";
import { useQuery } from "@tanstack/react-query";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { getInstitutions } from "../services/broker-service";
import { BrokerageLogo } from "./brokerage-logo";

/** An account a broker sync just created, as the sync result reports it. */
export interface NewSyncedAccount {
  localAccountId: string;
  institutionName?: string;
}

interface NewAccountsToastProps {
  accounts: NewSyncedAccount[];
  onReview: () => void;
  onDismiss: () => void;
}

const MAX_LOGOS = 4;

/** Toast shown when a broker sync created accounts while the user was elsewhere in the app. */
export function NewAccountsToast({
  accounts: newAccounts,
  onReview,
  onDismiss,
}: NewAccountsToastProps) {
  const { t, i18n } = useTranslation();
  const { accounts } = useAccounts({ filterActive: false, includeArchived: false });
  // Broker sync stores each broker's logo locally, as the Accounts settings page shows it.
  const { data: platforms } = useQuery({
    queryKey: [QueryKeys.PLATFORMS],
    queryFn: getInstitutions,
  });

  const brokers = useMemo(() => {
    const platformIdByAccountId = new Map(accounts.map((acc) => [acc.id, acc.platformId]));
    const logoByPlatformId = new Map((platforms ?? []).map((p) => [p.id, p.logoUrl]));
    const logoByName = new Map<string, string | undefined>();
    newAccounts.forEach(({ localAccountId, institutionName }) => {
      if (!institutionName || logoByName.get(institutionName)) return;
      const platformId = platformIdByAccountId.get(localAccountId);
      logoByName.set(institutionName, logoByPlatformId.get(platformId ?? "") ?? undefined);
    });
    return [...logoByName].map(([name, logoUrl]) => ({ name, logoUrl }));
  }, [accounts, newAccounts, platforms]);

  return (
    <div className="bg-popover text-popover-foreground w-full rounded-xl border p-4 shadow-lg">
      <div className="flex items-start gap-3">
        <div className="min-w-0 flex-1 space-y-3">
          {brokers.length > 0 && (
            <div className="flex">
              {brokers.slice(0, MAX_LOGOS).map((broker) => (
                <BrokerageLogo
                  key={broker.name}
                  brokerage={broker.logoUrl ? { aws_s3_logo_url: broker.logoUrl } : undefined}
                  name={broker.name}
                  className="ring-popover -ms-2 ring-2 first:ms-0"
                />
              ))}
            </div>
          )}
          <div className="space-y-0.5">
            <p className="text-sm font-semibold">
              {t("common:globalEvents.newAccountsDescription", { count: newAccounts.length })}
            </p>
            {brokers.length > 0 && (
              <p className="text-muted-foreground text-sm">
                {t("common:globalEvents.newAccountsFrom", {
                  brokers: new Intl.ListFormat(i18n.language).format(
                    brokers.map((broker) => broker.name),
                  ),
                })}
              </p>
            )}
          </div>
        </div>
        <Button
          variant="ghost"
          size="icon"
          className="-me-2 -mt-2 size-8 shrink-0"
          aria-label={t("common:close")}
          onClick={onDismiss}
        >
          <Icons.Close className="size-4" />
        </Button>
      </div>
      <Button size="sm" className="mt-4 w-full" onClick={onReview}>
        {t("connect:setup.reviewAccounts")}
      </Button>
    </div>
  );
}
