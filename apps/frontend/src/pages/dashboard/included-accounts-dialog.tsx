import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import { getAccountBalances, logger, updateAccount } from "@/adapters";
import { AccountTypeIconTile } from "@/components/account-type-icon";
import { accountBalance, totalBalance } from "@/features/spending/lib/account-balance";
import { useAccounts } from "@/hooks/use-accounts";
import { useBrokerLogos } from "@/hooks/use-institutions";
import { useNameComparator } from "@/hooks/use-name-comparator";
import { useIsMobileViewport } from "@/hooks/use-platform";
import { accountGroupOf } from "@/lib/account-grouping";
import {
  INCLUDE_IN_PURPOSES,
  isIncludedIn,
  setIncludedInMeta,
  type IncludeInTab,
} from "@/lib/account-meta";
import { shouldInvalidateAfterPortfolioUpdate } from "@/lib/query-invalidation";
import { QueryKeys } from "@/lib/query-keys";
import { useSettingsContext } from "@/lib/settings-provider";
import type { Account } from "@/lib/types";
import { cn } from "@/lib/utils";
import { PrivacyAmount } from "@wealthfolio/ui";
import { Button } from "@wealthfolio/ui/components/ui/button";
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
import { toast } from "@wealthfolio/ui/components/ui/use-toast";

const TEXT_KEYS: Record<IncludeInTab, { title: string; description: string }> = {
  investments: {
    title: "dashboard:included_accounts.title_investments",
    description: "dashboard:included_accounts.description_investments",
  },
  netWorth: {
    title: "dashboard:included_accounts.title_net_worth",
    description: "dashboard:included_accounts.description_net_worth",
  },
  spending: {
    title: "dashboard:included_accounts.title_spending",
    description: "dashboard:included_accounts.description_spending",
  },
};

interface AccountSection {
  key: string;
  /** Null for the accounts outside any group. */
  name: string | null;
  accounts: Account[];
}

interface IncludedAccountsDialogProps {
  tab: IncludeInTab;
  onClose: () => void;
}

/** Sets which accounts a dashboard tab counts, all at once. */
export function IncludedAccountsDialog({ tab, onClose }: IncludedAccountsDialogProps) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const { settings } = useSettingsContext();
  const baseCurrency = settings?.baseCurrency ?? "USD";
  const compareNames = useNameComparator();
  const brokerLogos = useBrokerLogos();
  // Hidden accounts count too, so they are listed.
  const { accounts, isLoading: isLoadingAccounts } = useAccounts({
    filterActive: false,
    accountPurpose: INCLUDE_IN_PURPOSES[tab],
  });
  const accountIds = useMemo(() => accounts.map(({ id }) => id).sort(), [accounts]);
  const { data: valuations, isLoading: isLoadingBalances } = useQuery({
    queryKey: [QueryKeys.latestValuations, "with-liabilities", accountIds],
    queryFn: () => getAccountBalances(accountIds),
    enabled: accountIds.length > 0,
  });

  const [choices, setChoices] = useState<Record<string, boolean>>({});
  const isIncluded = (account: Account) => choices[account.id] ?? isIncludedIn(account.meta, tab);
  const choose = (members: Account[], included: boolean) =>
    setChoices((current) => ({
      ...current,
      ...Object.fromEntries(members.map(({ id }) => [id, included])),
    }));
  const changed = accounts.filter(
    (account) => isIncluded(account) !== isIncludedIn(account.meta, tab),
  );

  const balances = useMemo(() => {
    const byAccount = new Map(valuations?.map((valuation) => [valuation.accountId, valuation]));
    return new Map(accounts.map(({ id }) => [id, accountBalance(byAccount.get(id), baseCurrency)]));
  }, [accounts, valuations, baseCurrency]);

  const sections = useMemo((): AccountSection[] => {
    const sizeOf = (members: Account[]) =>
      Math.abs(totalBalance(members.map(({ id }) => balances.get(id) ?? {})) ?? 0);
    const byKey = new Map<string, AccountSection>();
    const sorted = [...accounts].sort(
      (a, b) => sizeOf([b]) - sizeOf([a]) || compareNames(a.name, b.name),
    );
    for (const account of sorted) {
      const group = accountGroupOf(account, "group", new Map());
      const key = group?.key ?? "";
      const section = byKey.get(key) ?? { key, name: group?.name ?? null, accounts: [] };
      section.accounts.push(account);
      byKey.set(key, section);
    }
    return [...byKey.values()].sort(
      (a, b) =>
        Number(a.name === null) - Number(b.name === null) ||
        sizeOf(b.accounts) - sizeOf(a.accounts),
    );
  }, [accounts, balances, compareNames]);

  const save = useMutation({
    mutationFn: async () => {
      for (const account of changed) {
        await updateAccount({
          ...account,
          meta: setIncludedInMeta(account.meta, tab, isIncluded(account)),
        });
      }
    },
    onSuccess: onClose,
    onError: (error) => {
      logger.error(`Error saving the included accounts: ${String(error)}`);
      toast({ title: t("settings:messages.account.updatingFailed"), variant: "destructive" });
    },
    // Also after a failure, which can come once some accounts are saved.
    onSettled: () =>
      queryClient.invalidateQueries({
        predicate: (query) => shouldInvalidateAfterPortfolioUpdate(query.queryKey),
      }),
  });

  const isLoading = isLoadingAccounts || isLoadingBalances;

  return (
    <Dialog
      open
      onOpenChange={(open) => !open && !save.isPending && onClose()}
      useIsMobile={useIsMobileViewport}
    >
      <DialogContent
        className="flex flex-col gap-0 overflow-hidden p-0 [--overlay-max-height:min(46rem,85vh)] sm:max-w-xl"
        mobileClassName="flex flex-col gap-0 overflow-hidden p-0 [--overlay-max-height:88dvh]"
      >
        <DialogHeader className="shrink-0 gap-1.5 px-6 pt-6 pb-5">
          <DialogTitle className="text-balance max-sm:px-8">{t(TEXT_KEYS[tab].title)}</DialogTitle>
          <DialogDescription className="text-pretty max-sm:px-4">
            {t(TEXT_KEYS[tab].description)}
          </DialogDescription>
        </DialogHeader>

        <div className="min-h-0 flex-1 space-y-5 overflow-y-auto overscroll-contain px-6 pb-6 max-sm:px-4">
          {isLoading ? (
            <div className="space-y-2" aria-busy="true">
              {[0, 1, 2, 3].map((row) => (
                <Skeleton key={row} className="h-16 w-full rounded-xl" />
              ))}
            </div>
          ) : accounts.length === 0 ? (
            <p className="text-muted-foreground py-8 text-center text-sm">
              {t("dashboard:included_accounts.empty")}
            </p>
          ) : (
            sections.map((section) => {
              const allIncluded = section.accounts.every(isIncluded);
              const name = section.name ?? t("dashboard:included_accounts.no_group");
              return (
                <section key={section.key} aria-label={name}>
                  {sections.length > 1 && (
                    <div className="mb-1.5 flex min-h-6 items-center justify-between gap-3 px-1">
                      <h3 className="text-muted-foreground min-w-0 truncate text-xs font-medium">
                        <bdi>{name}</bdi>
                      </h3>
                      {section.accounts.length > 1 && (
                        <button
                          type="button"
                          disabled={save.isPending}
                          onClick={() => choose(section.accounts, !allIncluded)}
                          className="text-muted-foreground hover:text-foreground focus-visible:ring-ring relative shrink-0 rounded text-xs transition-colors outline-none after:absolute after:-inset-x-2 after:-inset-y-3 focus-visible:ring-2"
                        >
                          {allIncluded
                            ? t("dashboard:included_accounts.turn_all_off")
                            : t("dashboard:included_accounts.turn_all_on")}
                        </button>
                      )}
                    </div>
                  )}
                  <ul className="bg-card divide-border/60 divide-y overflow-hidden rounded-xl border">
                    {section.accounts.map((account) => (
                      <IncludedAccountRow
                        key={account.id}
                        account={account}
                        balance={balances.get(account.id)?.value}
                        brokerLogo={brokerLogos.get(account.platformId ?? "")}
                        included={isIncluded(account)}
                        disabled={save.isPending}
                        onChange={(included) => choose([account], included)}
                      />
                    ))}
                  </ul>
                </section>
              );
            })
          )}
        </div>

        <DialogFooter className="shrink-0 border-t px-6 py-4 max-sm:grid max-sm:grid-cols-2 max-sm:px-4 max-sm:pt-3 sm:items-center">
          {!isLoading && accounts.length > 0 && (
            <p
              aria-live="polite"
              className="text-muted-foreground text-sm tabular-nums max-sm:col-span-2 max-sm:text-center sm:me-auto"
            >
              {t("dashboard:included_accounts.summary", {
                included: accounts.filter(isIncluded).length,
                total: accounts.length,
              })}
            </p>
          )}
          <Button variant="outline" disabled={save.isPending} onClick={onClose}>
            {t("common:cancel")}
          </Button>
          <Button
            disabled={changed.length === 0 || save.isPending}
            aria-busy={save.isPending}
            onClick={() => save.mutate()}
          >
            {save.isPending && <Icons.Spinner className="size-4 animate-spin" />}
            {t("common:save")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function IncludedAccountRow({
  account,
  balance,
  brokerLogo,
  included,
  disabled,
  onChange,
}: {
  account: Account;
  /** In the account's currency; undefined when it is not known. */
  balance: number | undefined;
  brokerLogo: string | undefined;
  included: boolean;
  disabled: boolean;
  onChange: (included: boolean) => void;
}) {
  const { t } = useTranslation();
  const id = `included-account-${account.id}`;
  return (
    <li>
      {/* The whole row switches, so a finger need not hit the switch. */}
      <label
        htmlFor={id}
        className="hover:bg-muted/40 flex cursor-pointer items-center gap-3 px-3.5 py-3 transition-colors"
      >
        <AccountTypeIconTile
          accountType={account.accountType}
          accountId={account.id}
          platformId={account.platformId}
          brokerLogo={brokerLogo}
          className={cn(
            "size-9 rounded-lg transition-opacity [&_svg]:size-4.5",
            !included && "opacity-50",
          )}
        />
        <span className="min-w-0 flex-1">
          <span
            className={cn(
              "block truncate text-sm leading-5 font-medium transition-colors",
              !included && "text-muted-foreground",
            )}
          >
            <bdi>{account.name}</bdi>
          </span>
          <span className="text-muted-foreground flex items-center gap-1.5 text-xs leading-4 tabular-nums">
            {balance === undefined ? (
              account.currency
            ) : (
              <PrivacyAmount value={balance} currency={account.currency} />
            )}
            {!account.isActive && (
              <>
                <span aria-hidden="true">·</span>
                {t("settings:accounts.badge_hidden")}
              </>
            )}
          </span>
        </span>
        <Switch
          id={id}
          aria-label={account.name}
          checked={included}
          disabled={disabled}
          onCheckedChange={onChange}
        />
      </label>
    </li>
  );
}
