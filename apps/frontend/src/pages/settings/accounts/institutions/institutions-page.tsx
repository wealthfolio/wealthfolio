import {
  AlertDialog,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  Badge,
  Button,
  Card,
  CardContent,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  Empty,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
  Icons,
  Separator,
  Skeleton,
} from "@wealthfolio/ui";
import { toast } from "@wealthfolio/ui/components/ui/use-toast";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import { InstitutionLogo, InstitutionLogoDialog } from "@/components/institution-logo";
import { SettingsList, SettingsListRow } from "@/components/settings-list";
import { useAccounts } from "@/hooks/use-accounts";
import { useInstitutionMutations, useInstitutions } from "@/hooks/use-institutions";
import { useNameComparator } from "@/hooks/use-name-comparator";
import { institutionName, isUserInstitution } from "@/lib/institution";
import type { Institution } from "@/lib/types";

import { SettingsBackLink } from "../../settings-back-link";
import { SettingsHeader } from "../../settings-header";
import { InstitutionNameDialog } from "./institution-name-dialog";

type OpenDialog =
  | { kind: "add" }
  | { kind: "rename" | "logo" | "delete"; institution: Institution };

export default function SettingsInstitutionsPage() {
  const { t } = useTranslation();
  const compareNames = useNameComparator();
  const { data: institutions, isLoading, isError, refetch } = useInstitutions();
  const {
    accounts,
    isLoading: accountsLoading,
    isError: accountsFailed,
  } = useAccounts({ filterActive: false, includeArchived: true });
  const [dialog, setDialog] = useState<OpenDialog>();
  const closeDialog = () => setDialog(undefined);

  const sorted = useMemo(
    () =>
      [...(institutions ?? [])].sort((a, b) =>
        compareNames(institutionName(a), institutionName(b)),
      ),
    [institutions, compareNames],
  );
  const accountCounts = useMemo(() => {
    if (accountsLoading || accountsFailed) return undefined;
    const counts = new Map<string, number>();
    for (const { platformId } of accounts) {
      if (platformId) counts.set(platformId, (counts.get(platformId) ?? 0) + 1);
    }
    return counts;
  }, [accounts, accountsLoading, accountsFailed]);

  return (
    <>
      <div className="space-y-6" data-testid="settings-institutions-page">
        <SettingsBackLink to="/settings/accounts" label={t("settings:nav.items.accounts")} />
        <SettingsHeader
          heading={t("settings:institutions.title")}
          text={t("settings:institutions.description")}
          backTo="/settings/accounts"
        >
          <Button
            size="icon"
            className="sm:hidden"
            onClick={() => setDialog({ kind: "add" })}
            aria-label={t("settings:institutions.add")}
          >
            <Icons.Plus className="h-4 w-4" />
          </Button>
          <Button
            size="sm"
            className="hidden sm:inline-flex"
            onClick={() => setDialog({ kind: "add" })}
          >
            <Icons.Plus className="me-2 h-4 w-4" />
            {t("settings:institutions.add")}
          </Button>
        </SettingsHeader>
        <Separator />

        {isLoading ? (
          <div className="space-y-4">
            <Skeleton className="h-12 w-full" />
            <Skeleton className="h-12 w-full" />
          </div>
        ) : isError ? (
          <Empty>
            <EmptyHeader>
              <EmptyMedia variant="icon">
                <Icons.AlertTriangle />
              </EmptyMedia>
              <EmptyTitle>{t("settings:institutions.load_failed")}</EmptyTitle>
            </EmptyHeader>
            <EmptyContent>
              <Button variant="outline" onClick={() => void refetch()}>
                {t("common:retry")}
              </Button>
            </EmptyContent>
          </Empty>
        ) : sorted.length === 0 ? (
          <Empty>
            <EmptyHeader>
              <EmptyMedia variant="icon">
                <Icons.Landmark />
              </EmptyMedia>
              <EmptyTitle>{t("settings:institutions.empty_title")}</EmptyTitle>
              <EmptyDescription>{t("settings:institutions.empty_description")}</EmptyDescription>
            </EmptyHeader>
          </Empty>
        ) : (
          <Card>
            <CardContent className="pt-6">
              <SettingsList label={t("settings:institutions.title")}>
                {sorted.map((institution) => (
                  <li key={institution.id}>
                    <InstitutionRow
                      institution={institution}
                      accountCount={accountCounts && (accountCounts.get(institution.id) ?? 0)}
                      onOpen={(kind) => setDialog({ kind, institution })}
                    />
                  </li>
                ))}
              </SettingsList>
            </CardContent>
          </Card>
        )}
      </div>

      {(dialog?.kind === "add" || dialog?.kind === "rename") && (
        <InstitutionNameDialog
          institution={dialog.kind === "rename" ? dialog.institution : undefined}
          institutions={sorted}
          onClose={closeDialog}
        />
      )}
      {dialog?.kind === "logo" && (
        <InstitutionLogoDialog institution={dialog.institution} onClose={closeDialog} />
      )}
      {dialog?.kind === "delete" && (
        <InstitutionDeleteDialog institution={dialog.institution} onClose={closeDialog} />
      )}
    </>
  );
}

function InstitutionRow({
  institution,
  accountCount,
  onOpen,
}: {
  institution: Institution;
  /** Undefined until the accounts are known. */
  accountCount?: number;
  onOpen: (kind: "rename" | "logo" | "delete") => void;
}) {
  const { t } = useTranslation();
  const name = institutionName(institution);
  // A connected broker's name would come back with the next sync.
  const canEdit = isUserInstitution(institution);
  return (
    <SettingsListRow
      media={<InstitutionLogo institution={institution} className="size-9" />}
      title={name}
      badges={!canEdit && <Badge variant="secondary">{t("settings:institutions.connected")}</Badge>}
      meta={
        accountCount === undefined ? null : t("dashboard:accounts_count", { count: accountCount })
      }
      actions={
        <DropdownMenu>
          <DropdownMenuTrigger
            render={<Button variant="ghost" size="icon-xs" />}
            aria-label={t("settings:institutions.actions", { name })}
          >
            <Icons.MoreVertical className="h-4 w-4" />
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            {canEdit && (
              <DropdownMenuItem onClick={() => onOpen("rename")}>
                {t("settings:institutions.rename")}
              </DropdownMenuItem>
            )}
            <DropdownMenuItem onClick={() => onOpen("logo")}>
              {t("common:image.change_logo")}
            </DropdownMenuItem>
            {canEdit && (
              <DropdownMenuItem
                className="text-destructive focus:text-destructive"
                onClick={() => onOpen("delete")}
              >
                {t("common:delete")}
              </DropdownMenuItem>
            )}
          </DropdownMenuContent>
        </DropdownMenu>
      }
    />
  );
}

function InstitutionDeleteDialog({
  institution,
  onClose,
}: {
  institution: Institution;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const { remove } = useInstitutionMutations();

  const confirm = async () => {
    try {
      await remove.mutateAsync(institution.id);
      onClose();
    } catch (error) {
      // The dialog stays open to try again.
      toast({
        title: t("settings:institutions.delete_failed"),
        description: error instanceof Error ? error.message : String(error),
        variant: "destructive",
      });
    }
  };

  return (
    <AlertDialog open onOpenChange={(open) => !open && !remove.isPending && onClose()}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>
            {t("settings:institutions.delete_title", { name: institutionName(institution) })}
          </AlertDialogTitle>
          <AlertDialogDescription>
            {t("settings:institutions.delete_description")}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <Button variant="outline" disabled={remove.isPending} onClick={onClose}>
            {t("common:cancel")}
          </Button>
          <Button variant="destructive" disabled={remove.isPending} onClick={() => void confirm()}>
            {t("common:delete")}
          </Button>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
