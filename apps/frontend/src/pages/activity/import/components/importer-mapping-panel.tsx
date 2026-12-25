import { AccountSelector } from "@/components/account-selector";
import { useIsMobileViewport } from "@/hooks/use-platform";
import type { Account, ImportTemplateData } from "@/lib/types";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Label } from "@wealthfolio/ui/components/ui/label";
import { useTranslation } from "react-i18next";
import { ImportAlert } from "./import-alert";
import { PhoneAccountField, PhoneAccountPicker } from "./phone-account-picker";
import { TemplatePicker } from "./template-picker";

interface StatementAccount {
  /** The account reference as the file writes it. */
  reference: string;
  count: number;
  mappedAccountId?: string;
}

interface ImporterMappingPanelProps {
  templates: ImportTemplateData[];
  selectedTemplateId: string;
  onSelectTemplate: (templateId: string) => void;
  importerName: string;
  /** Whether the importer recognizes the file. */
  recognized: boolean;
  /** Whether the file names its accounts; otherwise rows go to the chosen account. */
  readsAccounts: boolean;
  statementAccounts: StatementAccount[];
  accounts: Account[];
  onAccountChange: (reference: string, accountId: string) => void;
  /** Rows without an account and nowhere to go. */
  unassignedRowsCount: number;
}

/**
 * The mapping step for a built-in importer: it reads every column itself, so
 * the user only says which account each of the file's accounts is.
 */
export function ImporterMappingPanel({
  templates,
  selectedTemplateId,
  onSelectTemplate,
  importerName,
  recognized,
  readsAccounts,
  statementAccounts,
  accounts,
  onAccountChange,
  unassignedRowsCount,
}: ImporterMappingPanelProps) {
  const { t } = useTranslation();
  const isPhone = useIsMobileViewport();

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-4">
      <div className="bg-muted/20 space-y-1.5 rounded-lg border p-4">
        <Label>{t("activity:import.template.label")}</Label>
        <TemplatePicker
          templates={templates}
          selectedTemplateId={selectedTemplateId}
          onSelect={onSelectTemplate}
        />
      </div>

      {recognized ? (
        <ImportAlert
          variant="info"
          size="sm"
          className="mb-0"
          title={t("activity:import.importer.readByTitle", { name: importerName })}
          description={
            readsAccounts
              ? t("activity:import.importer.readByDescription")
              : t("activity:import.importer.readByDescriptionOneAccount")
          }
        />
      ) : (
        <ImportAlert
          variant="destructive"
          size="sm"
          className="mb-0"
          title={t("activity:import.importer.mismatchTitle", { name: importerName })}
          description={t("activity:import.importer.mismatchDescription", { name: importerName })}
        />
      )}

      {unassignedRowsCount > 0 && (
        <ImportAlert
          variant="destructive"
          size="sm"
          className="mb-0"
          title={t("activity:import.mapping.accountAssignmentRequired")}
          description={t("activity:import.mapping.accountAssignmentBlankRows", {
            count: unassignedRowsCount,
          })}
        />
      )}

      {recognized && statementAccounts.length > 0 && (
        <div className="rounded-lg border">
          <div className="flex items-center gap-2 border-b px-4 py-3">
            <Icons.Wallet className="text-muted-foreground size-4" />
            <h3 className="text-sm font-medium">{t("activity:import.importer.accountsTitle")}</h3>
          </div>
          <ul className="divide-y">
            {statementAccounts.map(({ reference, count, mappedAccountId }) => (
              <li key={reference} className="flex flex-wrap items-center gap-3 px-4 py-2">
                <div className="min-w-0 flex-1">
                  <p className="truncate font-mono text-sm" title={reference}>
                    {reference}
                  </p>
                  <p className="text-muted-foreground text-xs">
                    {t("activity:import.mapping.totalRows", { count })}
                  </p>
                </div>
                {isPhone ? (
                  <div className="w-full">
                    <PhoneAccountPicker
                      selectedAccountId={mappedAccountId}
                      onSelect={(account) => onAccountChange(reference, account.id)}
                      description={reference}
                      trigger={
                        <PhoneAccountField
                          account={accounts.find((account) => account.id === mappedAccountId)}
                        />
                      }
                    />
                  </div>
                ) : (
                  <div className="min-w-45">
                    <AccountSelector
                      selectedAccount={accounts.find((account) => account.id === mappedAccountId)}
                      setSelectedAccount={(account) => onAccountChange(reference, account.id)}
                      variant="form"
                    />
                  </div>
                )}
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
}
