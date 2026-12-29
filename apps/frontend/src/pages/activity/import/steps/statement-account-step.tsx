import { getAccounts } from "@/adapters";
import { AccountSelector } from "@/components/account-selector";
import { useIsMobileViewport } from "@/hooks/use-platform";
import { QueryKeys } from "@/lib/query-keys";
import type { Account } from "@/lib/types";
import { cn } from "@/lib/utils";
import { useQuery } from "@tanstack/react-query";
import { Card } from "@wealthfolio/ui/components/ui/card";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { useCallback, useMemo } from "react";
import { useTranslation } from "react-i18next";
import { ImportAlert } from "../components/import-alert";
import { PhoneAccountField, PhoneAccountPicker } from "../components/phone-account-picker";
import { setMapping } from "../context/import-actions";
import { useImportContext } from "../context/import-context";
import { statementAccountResolved, statementAccountsResolved } from "../utils/statement-accounts";

/**
 * Account assignment for a typed statement (OFX). The statement's columns are
 * fixed, so this step only asks which account each statement account goes to.
 */
export function StatementAccountStep() {
  const { state, dispatch } = useImportContext();
  const { t } = useTranslation();
  const isPhone = useIsMobileViewport();
  const { statementAccounts: sourceAccounts, mapping } = state;

  const { data: accounts = [] } = useQuery<Account[], Error>({
    queryKey: [QueryKeys.ACCOUNTS, false],
    queryFn: () => getAccounts(),
  });
  const accountsById = useMemo(
    () => new Map(accounts.map((account) => [account.id, account])),
    [accounts],
  );
  const validAccountIds = useMemo(() => new Set(accountsById.keys()), [accountsById]);

  const accountMappings = mapping?.accountMappings;
  const assignedCount = sourceAccounts.filter(({ reference }) =>
    statementAccountResolved(reference, accountMappings, validAccountIds),
  ).length;
  const allAssigned = statementAccountsResolved(sourceAccounts, accountMappings, validAccountIds);

  const assign = useCallback(
    (reference: string, account: Account) => {
      if (!mapping) return;
      dispatch(
        setMapping({
          ...mapping,
          accountMappings: { ...mapping.accountMappings, [reference]: account.id },
        }),
      );
    },
    [dispatch, mapping],
  );

  return (
    <div className="flex flex-col gap-4">
      <ImportAlert
        variant={allAssigned ? "success" : "destructive"}
        size="sm"
        title={t("activity:import.statementAccounts.title")}
        description={t("activity:import.mapping.mappedCount", {
          mapped: assignedCount,
          total: sourceAccounts.length,
        })}
        icon={Icons.Wallet}
        rightIcon={allAssigned ? Icons.CheckCircle : Icons.AlertCircle}
      />

      <Card className="divide-y">
        <div className="text-muted-foreground flex items-center gap-4 px-4 py-2 text-xs">
          <span>{t("activity:import.statementAccounts.statementAccount")}</span>
          <span className="ms-auto">{t("activity:import.statementAccounts.importInto")}</span>
        </div>
        {sourceAccounts.map(({ reference, transactionCount }) => {
          const mappedId = accountMappings?.[reference];
          const selected = (mappedId && accountsById.get(mappedId)) || null;
          return (
            <div
              key={reference}
              className="flex flex-col gap-2 px-4 py-3 sm:flex-row sm:items-center sm:gap-4"
              data-testid="statement-account-row"
            >
              <div className="min-w-0">
                <p className="truncate font-mono text-sm" title={reference}>
                  {reference}
                </p>
                <p className="text-muted-foreground text-xs">
                  {t("activity:import.statementAccounts.transactions", {
                    count: transactionCount,
                  })}
                </p>
              </div>
              <div className={cn("sm:ms-auto sm:w-64", !selected && "text-warning")}>
                {isPhone ? (
                  <PhoneAccountPicker
                    selectedAccountId={selected?.id}
                    onSelect={(account) => assign(reference, account)}
                    description={reference}
                    trigger={<PhoneAccountField account={selected} />}
                  />
                ) : (
                  <AccountSelector
                    selectedAccount={selected}
                    setSelectedAccount={(account) => assign(reference, account)}
                    variant="form"
                  />
                )}
              </div>
            </div>
          );
        })}
      </Card>
    </div>
  );
}
