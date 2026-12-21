import { useQuery } from "@tanstack/react-query";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

import { getAccountBalances } from "@/adapters";
import { AccountTypeIconTile, IconTile } from "@/components/account-type-icon";
import { DashboardSectionHeader } from "@/components/dashboard-section";
import { InstitutionLogo } from "@/components/institution-logo";
import {
  ViewMenu,
  ViewMenuAction,
  ViewMenuOptions,
  ViewMenuSeparator,
  ViewMenuSwitch,
} from "@/components/view-menu";
import { useAccounts } from "@/hooks/use-accounts";
import { useBrokerLogos, useInstitutionNames } from "@/hooks/use-institutions";
import { useNameComparator } from "@/hooks/use-name-comparator";
import { usePersistentState } from "@/hooks/use-persistent-state";
import { accountGroupOf, type AccountGrouping } from "@/lib/account-grouping";
import { accountRanks, mergeAccountOrder } from "@/lib/account-order";
import { getAccountTypeIcon } from "@/lib/account-type-icons";
import { AccountPurpose } from "@/lib/constants";
import { QueryKeys } from "@/lib/query-keys";
import { useSettingsContext } from "@/lib/settings-provider";
import type { Account } from "@/lib/types";
import { cn } from "@/lib/utils";
import { AccountOrderDialog } from "@/pages/dashboard/account-order-dialog";
import { PrivacyAmount } from "@wealthfolio/ui";
import { cardSurfaceClassName } from "@wealthfolio/ui/components/ui/card";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Skeleton } from "@wealthfolio/ui/components/ui/skeleton";

import { useSpendingSettings } from "../hooks/use-spending-settings";
import {
  accountBalance,
  areAllCreditCards,
  creditCardState,
  totalBalance,
  type AccountBalance,
} from "../lib/account-balance";
import { isCreditCardAccountType } from "../lib/constants";

type SpendingAccountGrouping = AccountGrouping | "type";
type SpendingAccountSorting = "value" | "name" | "custom";

interface AccountRow {
  key: string;
  name: string;
  accounts: Account[];
  /** Set when the row stands for a group rather than its only account. */
  isGroup: boolean;
}

const tileClassName = "size-9 rounded-[min(0.75rem,var(--card-radius))] [&_svg]:size-4.5";
const rowClassName =
  "flex w-full items-center justify-between gap-3 px-4 py-3 text-start outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring md:px-5 md:py-4";

/** The cards and bank accounts Spending tracks, with what each one owes or holds. */
export function SpendingAccounts() {
  const { t } = useTranslation();
  const { settings, updateSettings } = useSettingsContext();
  const baseCurrency = settings?.baseCurrency ?? "USD";
  const compareNames = useNameComparator();
  const { accountIds: trackedIds, isLoading: isLoadingTracked } = useSpendingSettings();
  const { accounts: spendingAccounts, isLoading: isLoadingAccounts } = useAccounts({
    accountPurpose: AccountPurpose.SPENDING,
  });

  const [grouping, setGrouping] = usePersistentState<SpendingAccountGrouping>(
    "spending-accounts-group-by",
    "type",
  );
  const [sorting, setSorting] = usePersistentState<SpendingAccountSorting>(
    "spending-accounts-sort-by",
    "value",
  );
  const [showIcons, setShowIcons] = usePersistentState("spending-accounts-show-icons", true);
  const [openGroups, setOpenGroups] = usePersistentState<string[]>(
    "spending-accounts-open-groups",
    [],
  );
  const [menuOpen, setMenuOpen] = useState(false);
  const [reordering, setReordering] = useState(false);
  const { names: institutionNames, isLoading: isLoadingInstitutions } = useInstitutionNames(
    grouping === "institution",
  );
  const brokerLogos = useBrokerLogos({ enabled: showIcons || reordering });

  const accounts = useMemo(
    () => spendingAccounts.filter((account) => trackedIds.includes(account.id)),
    [spendingAccounts, trackedIds],
  );
  const accountIds = useMemo(() => accounts.map((account) => account.id).sort(), [accounts]);
  const {
    data: valuations,
    isLoading: isLoadingBalances,
    isError,
  } = useQuery({
    queryKey: [QueryKeys.latestValuations, "with-liabilities", accountIds],
    queryFn: () => getAccountBalances(accountIds),
    enabled: accountIds.length > 0,
  });

  const balances = useMemo(() => {
    const byAccount = new Map(valuations?.map((valuation) => [valuation.accountId, valuation]));
    return new Map<string, AccountBalance>(
      accounts.map((account) => [
        account.id,
        // Without an answer no balance is known, which is not the same as zero.
        valuations ? accountBalance(account, byAccount.get(account.id), baseCurrency) : {},
      ]),
    );
  }, [accounts, valuations, baseCurrency]);

  const rankOf = useMemo(() => accountRanks(settings?.accountOrder ?? []), [settings]);

  const rows = useMemo(() => {
    const sizeOf = (members: Account[]) =>
      Math.abs(totalBalance(members.map(({ id }) => balances.get(id) ?? {})) ?? 0);
    const rank = (members: Account[]) => Math.min(...members.map(({ id }) => rankOf(id)));
    const compare = (a: AccountRow, b: AccountRow) => {
      if (sorting === "name") return compareNames(a.name, b.name);
      // A group takes the place of its first account.
      const byRank = sorting === "custom" ? rank(a.accounts) - rank(b.accounts) : 0;
      return byRank || sizeOf(b.accounts) - sizeOf(a.accounts) || compareNames(a.name, b.name);
    };
    const accountRow = (account: Account): AccountRow => ({
      key: account.id,
      name: account.name,
      accounts: [account],
      isGroup: false,
    });

    const groups = new Map<string, AccountRow>();
    const standalone: AccountRow[] = [];
    for (const row of accounts.map(accountRow).sort(compare)) {
      const [account] = row.accounts;
      const group =
        grouping === "type"
          ? {
              key: `type:${account.accountType}`,
              name: isCreditCardAccountType(account.accountType)
                ? t("spending:accountsCard.creditCards")
                : t("spending:accountsCard.bankAccounts"),
            }
          : accountGroupOf(account, grouping, institutionNames);
      if (!group) {
        standalone.push(row);
        continue;
      }
      const entry = groups.get(group.key) ?? { ...group, accounts: [], isGroup: true };
      entry.accounts.push(account);
      groups.set(group.key, entry);
    }

    // A group of one would only hide its account behind a click.
    const groupRows = [...groups.values()].map((group) =>
      group.accounts.length === 1 ? accountRow(group.accounts[0]) : group,
    );
    if (grouping === "type") {
      return groupRows.sort(
        (a, b) => Number(areAllCreditCards(b.accounts)) - Number(areAllCreditCards(a.accounts)),
      );
    }
    // Groups come first, except in the user's own order, which places each row.
    return [...groupRows, ...standalone].sort(
      (a, b) => (sorting === "custom" ? 0 : Number(b.isGroup) - Number(a.isGroup)) || compare(a, b),
    );
  }, [accounts, balances, compareNames, grouping, institutionNames, rankOf, sorting, t]);

  const isLoading = isLoadingTracked || isLoadingAccounts || isLoadingInstitutions;
  if (!isLoading && accounts.length === 0) return null;

  const accountsToReorder = () =>
    [...accounts].sort(
      (a, b) =>
        rankOf(a.id) - rankOf(b.id) ||
        Math.abs(balances.get(b.id)?.baseValue ?? 0) - Math.abs(balances.get(a.id)?.baseValue ?? 0),
    );

  const balanceOf = (members: Account[], isGroup: boolean) => (
    <BalanceAmount
      balance={
        isGroup
          ? totalBalance(members.map(({ id }) => balances.get(id) ?? {}))
          : balances.get(members[0].id)?.value
      }
      currency={isGroup ? baseCurrency : members[0].currency}
      isCreditCard={areAllCreditCards(members)}
      isLoading={isLoadingBalances}
      showUnavailable={isError || !isGroup}
    />
  );

  const accountLink = (account: Account) => (
    <Link
      to={`/accounts/${account.id}`}
      className={cn(rowClassName, "hover:bg-muted/40 transition-colors")}
    >
      {showIcons && (
        <AccountTypeIconTile
          accountType={account.accountType}
          accountId={account.id}
          platformId={account.platformId}
          brokerLogo={brokerLogos.get(account.platformId ?? "")}
          className={tileClassName}
        />
      )}
      <RowText
        name={account.name}
        detail={
          isCreditCardAccountType(account.accountType)
            ? t("settings:accounts_form_type_credit_card")
            : t("spending:accountsCard.bankAccount")
        }
      />
      {balanceOf([account], false)}
      <Icons.ChevronRight className="text-muted-foreground size-4 shrink-0 rtl:rotate-180" />
    </Link>
  );

  return (
    <div className="w-full" data-testid="spending-accounts">
      <DashboardSectionHeader
        title={t("dashboard:accounts")}
        action={
          <ViewMenu
            label={t("dashboard:accounts_view.label")}
            disabled={isLoading}
            open={menuOpen}
            onOpenChange={setMenuOpen}
          >
            <ViewMenuOptions
              title={t("dashboard:accounts_view.group_by")}
              value={grouping}
              onChange={setGrouping}
              options={[
                { value: "type", label: t("common:type") },
                { value: "group", label: t("settings:accounts_form_group_label") },
                { value: "institution", label: t("account:institution") },
                { value: "none", label: t("dashboard:accounts_view.no_grouping") },
              ]}
            />
            <ViewMenuSeparator />
            <ViewMenuOptions
              title={t("dashboard:holdings.filter_sort_by")}
              value={sorting}
              onChange={setSorting}
              options={[
                { value: "value", label: t("dashboard:holdings.sort_total_value") },
                { value: "name", label: t("common:name") },
                { value: "custom", label: t("dashboard:accounts_view.custom_order") },
              ]}
            />
            <ViewMenuSeparator />
            <ViewMenuSwitch
              label={t("dashboard:accounts_view.show_icons")}
              checked={showIcons}
              onChange={setShowIcons}
            />
            <ViewMenuAction
              label={t("dashboard:accounts_view.reorder")}
              onClick={() => {
                setMenuOpen(false);
                setReordering(true);
              }}
            />
          </ViewMenu>
        }
      />
      <div className="space-y-2 md:space-y-3">
        {isLoading
          ? [0, 1].map((index) => (
              <div key={index} className={cn(cardSurfaceClassName, rowClassName)}>
                {showIcons && <Skeleton className={cn(tileClassName, "shrink-0")} />}
                <Skeleton className="h-10 flex-1" />
              </div>
            ))
          : rows.map((row) => {
              if (!row.isGroup) {
                return (
                  <div key={row.key} className={cn(cardSurfaceClassName, "overflow-hidden")}>
                    {accountLink(row.accounts[0])}
                  </div>
                );
              }
              const isOpen = openGroups.includes(row.key);
              const [first] = row.accounts;
              return (
                <div key={row.key} className={cn(cardSurfaceClassName, "overflow-hidden")}>
                  <button
                    type="button"
                    aria-expanded={isOpen}
                    className={cn(
                      rowClassName,
                      "hover:bg-muted/40 cursor-pointer transition-colors",
                    )}
                    onClick={() =>
                      setOpenGroups(
                        isOpen
                          ? openGroups.filter((key) => key !== row.key)
                          : [...openGroups, row.key],
                      )
                    }
                  >
                    {!showIcons ? null : grouping === "institution" && first.platformId ? (
                      <InstitutionLogo
                        institution={{
                          id: first.platformId,
                          name: row.name,
                          logoUrl: brokerLogos.get(first.platformId),
                        }}
                        className={tileClassName}
                      />
                    ) : (
                      <IconTile
                        icon={
                          grouping === "type"
                            ? getAccountTypeIcon(first.accountType)
                            : Icons.WalletCards
                        }
                        className={tileClassName}
                      />
                    )}
                    <RowText
                      name={row.name}
                      detail={t("dashboard:accounts_count", { count: row.accounts.length })}
                    />
                    {balanceOf(row.accounts, true)}
                    <Icons.ChevronDown
                      className={cn(
                        "text-muted-foreground size-4 shrink-0 transition-transform duration-200",
                        isOpen && "rotate-180",
                      )}
                    />
                  </button>
                  {isOpen && (
                    <div className="divide-border/50 border-border/50 divide-y border-t">
                      {row.accounts.map((account) => (
                        <div key={account.id}>{accountLink(account)}</div>
                      ))}
                    </div>
                  )}
                </div>
              );
            })}
      </div>
      {reordering && (
        <AccountOrderDialog
          accounts={accountsToReorder()}
          brokerLogos={brokerLogos}
          onSave={async (ids) => {
            await updateSettings({
              accountOrder: mergeAccountOrder(settings?.accountOrder ?? [], ids),
            });
            setSorting("custom");
          }}
          onClose={() => setReordering(false)}
        />
      )}
    </div>
  );
}

function RowText({ name, detail }: { name: string; detail: string }) {
  return (
    <span className="flex min-w-0 flex-1 flex-col gap-1">
      <span className="text-base leading-tight font-medium tracking-tight break-words">
        <bdi>{name}</bdi>
      </span>
      <span className="text-muted-foreground truncate text-sm">{detail}</span>
    </span>
  );
}

/** A card's balance reads as an amount owed, in credit or paid off; others show their sign. */
function BalanceAmount({
  balance,
  currency,
  isCreditCard,
  isLoading,
  showUnavailable,
}: {
  balance: number | undefined;
  currency: string;
  isCreditCard: boolean;
  isLoading: boolean;
  /** Whether an unknown balance says so; a group's count can stand without its total. */
  showUnavailable: boolean;
}) {
  const { t } = useTranslation();
  if (isLoading) return <Skeleton className="h-5 w-24 shrink-0" />;
  if (balance === undefined) {
    return showUnavailable ? (
      <span className="text-muted-foreground shrink-0 text-sm">
        {t("performance:not_available")}
      </span>
    ) : null;
  }
  const state = isCreditCard ? creditCardState(balance) : undefined;
  return (
    <span className="flex shrink-0 flex-col items-end gap-1">
      <span className="text-base leading-tight font-semibold">
        <PrivacyAmount value={state ? Math.abs(balance) : balance} currency={currency} />
      </span>
      {state && (
        <span className="text-muted-foreground text-sm">
          {state === "owed"
            ? t("holdings:liability_cards.owed")
            : state === "credit"
              ? t("spending:accountsCard.inCredit")
              : t("holdings:liability_cards.paid_off")}
        </span>
      )}
    </span>
  );
}
