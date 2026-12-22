import { useQuery } from "@tanstack/react-query";
import { useCallback, useMemo, useState } from "react";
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
import { useAccountGroupOrder, useAccountOrder } from "@/hooks/use-account-order";
import { useAccounts } from "@/hooks/use-accounts";
import { useBrokerLogos, useInstitutionNames } from "@/hooks/use-institutions";
import { useNameComparator } from "@/hooks/use-name-comparator";
import { usePersistentState } from "@/hooks/use-persistent-state";
import { accountGroupOf, type AccountGrouping } from "@/lib/account-grouping";
import { getAccountTypeIcon } from "@/lib/account-type-icons";
import { AccountPurpose } from "@/lib/constants";
import { QueryKeys } from "@/lib/query-keys";
import { useSettingsContext } from "@/lib/settings-provider";
import type { Account } from "@/lib/types";
import { cn } from "@/lib/utils";
import {
  AccountOrderDialog,
  OrderDialog,
  type OrderItem,
} from "@/pages/dashboard/account-order-dialog";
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
  /** The group the row takes the place of, also when it shows the group's only account. */
  groupKey?: string;
}

const tileClassName = "size-9 rounded-[min(0.75rem,var(--card-radius))] [&_svg]:size-4.5";
const rowClassName =
  "flex w-full items-center justify-between gap-3 px-4 py-3 text-start outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring md:px-5 md:py-4";

/** The cards and bank accounts Spending tracks, with what each one owes or holds. */
export function SpendingAccounts() {
  const { t } = useTranslation();
  const { settings } = useSettingsContext();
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
  const [groupSorting, setGroupSorting] = usePersistentState<SpendingAccountSorting>(
    "spending-accounts-group-sort-by",
    "value",
  );
  const [showIcons, setShowIcons] = usePersistentState("spending-accounts-show-icons", true);
  const [openGroups, setOpenGroups] = usePersistentState<string[]>(
    "spending-accounts-open-groups",
    [],
  );
  const [menuOpen, setMenuOpen] = useState(false);
  const [reordering, setReordering] = useState<"accounts" | "groups" | null>(null);
  const { names: institutionNames, isLoading: isLoadingInstitutions } = useInstitutionNames(
    grouping === "institution",
  );
  const brokerLogos = useBrokerLogos({ enabled: showIcons || reordering !== null });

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
        valuations ? accountBalance(byAccount.get(account.id), baseCurrency) : {},
      ]),
    );
  }, [accounts, valuations, baseCurrency]);

  const { rankOf, saveOrder } = useAccountOrder();
  const { rankOf: groupRankOf, saveOrder: saveGroupOrder } = useAccountGroupOrder();

  const sizeOf = useCallback(
    (members: Account[]) =>
      Math.abs(totalBalance(members.map(({ id }) => balances.get(id) ?? {})) ?? 0),
    [balances],
  );

  const rows = useMemo(() => {
    // Sorts groups by `groupSorting` and accounts by `sorting`, each row by its key.
    const comparator =
      (by: SpendingAccountSorting, rank: (key: string) => number) =>
      (a: AccountRow, b: AccountRow) => {
        if (by === "name") return compareNames(a.name, b.name);
        const byRank = by === "custom" ? rank(a.key) - rank(b.key) : 0;
        return byRank || sizeOf(b.accounts) - sizeOf(a.accounts) || compareNames(a.name, b.name);
      };
    const compare = comparator(sorting, rankOf);
    const compareGroups = comparator(groupSorting, groupRankOf);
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
      const entry = groups.get(group.key) ?? {
        ...group,
        accounts: [],
        isGroup: true,
        groupKey: group.key,
      };
      entry.accounts.push(account);
      groups.set(group.key, entry);
    }

    // A grouping that leaves every account on its own lists accounts.
    if (![...groups.values()].some((group) => group.accounts.length > 1)) {
      return [...groups.values(), ...standalone]
        .map((row) => accountRow(row.accounts[0]))
        .sort(compare);
    }
    // Groups come first. A group of one would only hide its account behind a click, so
    // it shows its account, in the group's place.
    const groupRows = [...groups.values()].map((group) =>
      group.accounts.length === 1
        ? { ...group, name: group.accounts[0].name, isGroup: false }
        : group,
    );
    return [...groupRows.sort(compareGroups), ...standalone.sort(compare)];
  }, [
    accounts,
    compareNames,
    grouping,
    groupRankOf,
    groupSorting,
    institutionNames,
    rankOf,
    sizeOf,
    sorting,
    t,
  ]);

  const isLoading = isLoadingTracked || isLoadingAccounts || isLoadingInstitutions;
  if (!isLoading && accounts.length === 0) return null;

  const accountsToReorder = () =>
    [...accounts].sort(
      (a, b) =>
        rankOf(a.id) - rankOf(b.id) ||
        Math.abs(balances.get(b.id)?.baseValue ?? 0) - Math.abs(balances.get(a.id)?.baseValue ?? 0),
    );

  // The groups on screen, in the user's order and then by size.
  // The menu orders groups when there are groups to put in order, not only when a
  // grouping is picked: accounts without an institution, say, stay accounts, and with
  // one group the accounts' sort is what changes the list.
  const isGrouped = rows.filter((row) => row.groupKey).length > 1;

  const groupsToReorder = (): OrderItem[] =>
    rows
      .filter((row) => row.groupKey)
      .sort(
        (a, b) =>
          groupRankOf(a.key) - groupRankOf(b.key) || sizeOf(b.accounts) - sizeOf(a.accounts),
      )
      .map((row) => ({
        id: row.key,
        name: row.name,
        icon: groupIcon(row, "size-6 rounded-md"),
      }));

  /** A group's logo or icon: its institution's, its account type's, or a group's. */
  const groupIcon = (row: AccountRow, className?: string) => {
    const [first] = row.accounts;
    return grouping === "institution" && first.platformId ? (
      <InstitutionLogo
        institution={{
          id: first.platformId,
          name: row.name,
          logoUrl: brokerLogos.get(first.platformId),
        }}
        className={className}
      />
    ) : (
      <IconTile
        icon={grouping === "type" ? getAccountTypeIcon(first.accountType) : Icons.WalletCards}
        className={className}
      />
    );
  };

  const sortOptions: { value: SpendingAccountSorting; label: string }[] = [
    { value: "value", label: t("dashboard:holdings.sort_total_value") },
    { value: "name", label: t("common:name") },
    { value: "custom", label: t("dashboard:accounts_view.custom_order") },
  ];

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
            {/* Grouped, the list's rows are its groups; otherwise, its accounts. */}
            <ViewMenuOptions
              title={t("dashboard:holdings.filter_sort_by")}
              value={isGrouped ? groupSorting : sorting}
              onChange={isGrouped ? setGroupSorting : setSorting}
              options={sortOptions}
            />
            <ViewMenuSeparator />
            <ViewMenuSwitch
              label={t("dashboard:accounts_view.show_icons")}
              checked={showIcons}
              onChange={setShowIcons}
            />
            <ViewMenuAction
              label={
                isGrouped
                  ? t("dashboard:accounts_view.reorder_groups")
                  : t("dashboard:accounts_view.reorder")
              }
              onClick={() => {
                setMenuOpen(false);
                setReordering(isGrouped ? "groups" : "accounts");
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
                    {showIcons && groupIcon(row, tileClassName)}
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
      {reordering === "accounts" && (
        <AccountOrderDialog
          accounts={accountsToReorder()}
          brokerLogos={brokerLogos}
          onSave={async (ids) => {
            await saveOrder(ids);
            setSorting("custom");
          }}
          onClose={() => setReordering(null)}
        />
      )}
      {reordering === "groups" && (
        <OrderDialog
          title={t("dashboard:accounts_view.reorder_groups_title")}
          description={t("dashboard:accounts_view.reorder_groups_description")}
          items={groupsToReorder()}
          onSave={async (keys) => {
            await saveGroupOrder(keys);
            setGroupSorting("custom");
          }}
          onClose={() => setReordering(null)}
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
