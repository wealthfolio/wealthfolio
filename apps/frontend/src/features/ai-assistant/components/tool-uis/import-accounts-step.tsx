import { Button } from "@wealthfolio/ui";
import { useState } from "react";
import { useTranslation } from "react-i18next";

import { useAccounts } from "@/hooks/use-accounts";
import { AccountAssignmentRow } from "@/pages/activity/import/components/account-assignment-row";
import {
  accountsChosen,
  DONT_IMPORT,
  type AccountChoices,
  type FileAccount,
} from "../../lib/file-accounts";

interface ImportAccountsStepProps {
  fileAccounts: FileAccount[];
  initialChoices: AccountChoices;
  onContinue: (choices: AccountChoices) => void;
  /** Returns to the rows already read; without it there are none yet. */
  onCancel?: () => void;
}

/** Asks which account each of the file's accounts is imported into. */
export function ImportAccountsStep({
  fileAccounts,
  initialChoices,
  onContinue,
  onCancel,
}: ImportAccountsStepProps) {
  const { t } = useTranslation();
  const { accounts } = useAccounts();
  const [choices, setChoices] = useState(initialChoices);
  const accountFor = (choice: string | undefined) =>
    accounts.find((account) => account.id === choice);
  const isSeveral = fileAccounts.length > 1;
  const firstChoice = choices[fileAccounts[0]?.reference];
  const sharedChoice = fileAccounts.every(({ reference }) => choices[reference] === firstChoice)
    ? firstChoice
    : undefined;

  return (
    <div className="space-y-4">
      <p className="text-muted-foreground text-sm">{t("ai:importCsv.chooseAccounts")}</p>
      <ul className="divide-y rounded-lg border">
        {isSeveral && (
          <AccountAssignmentRow
            reference={t("ai:importCsv.oneAccountForAll")}
            description={t("ai:importCsv.oneAccountForAll")}
            account={accountFor(sharedChoice)}
            onSelect={(account) =>
              setChoices(
                Object.fromEntries(fileAccounts.map(({ reference }) => [reference, account.id])),
              )
            }
          />
        )}
        {fileAccounts.map(({ reference, count }) => {
          const label =
            reference || t(isSeveral ? "ai:importCsv.rowsWithoutAccount" : "ai:importCsv.allRows");
          const isLeftOut = choices[reference] === DONT_IMPORT;
          return (
            <AccountAssignmentRow
              key={reference}
              reference={
                <span className={reference ? "font-mono" : undefined} title={label}>
                  {label}
                </span>
              }
              description={label}
              detail={t("activity:import.mapping.totalRows", { count })}
              account={accountFor(choices[reference])}
              onSelect={(account) => setChoices({ ...choices, [reference]: account.id })}
            >
              {isSeveral && (
                <Button
                  type="button"
                  size="sm"
                  variant={isLeftOut ? "secondary" : "ghost"}
                  aria-pressed={isLeftOut}
                  onClick={() => setChoices({ ...choices, [reference]: DONT_IMPORT })}
                >
                  {t("ai:importCsv.dontImport")}
                </Button>
              )}
            </AccountAssignmentRow>
          );
        })}
      </ul>
      {onCancel && (
        <p className="text-muted-foreground text-xs">{t("ai:importCsv.changeAccountsHint")}</p>
      )}
      <div className="flex justify-end gap-2">
        {onCancel && (
          <Button type="button" variant="outline" onClick={onCancel}>
            {t("common:cancel")}
          </Button>
        )}
        <Button
          type="button"
          disabled={!accountsChosen(fileAccounts, choices)}
          onClick={() => onContinue(choices)}
        >
          {t("activity:import.toolbar.continue")}
        </Button>
      </div>
    </div>
  );
}
