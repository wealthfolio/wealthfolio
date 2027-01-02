import { cn } from "@/lib/utils";
import { useMemo, useState } from "react";
import { Alert, AlertDescription, AlertTitle } from "@wealthfolio/ui/components/ui/alert";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Card } from "@wealthfolio/ui/components/ui/card";
import { Input } from "@wealthfolio/ui/components/ui/input";
import { Label } from "@wealthfolio/ui/components/ui/label";
import { Popover, PopoverContent, PopoverTrigger } from "@wealthfolio/ui/components/ui/popover";
import { ExternalLink } from "@/components/external-link";
import { RadioGroup, RadioGroupItem, Spinner, Switch } from "@wealthfolio/ui";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { InfoIcon } from "@phosphor-icons/react/dist/csr/Info";
import { WarningIcon } from "@phosphor-icons/react/dist/csr/Warning";
import { updateAccount } from "@/adapters";
import { AccountTypeIconTile } from "@/components/account-type-icon";
import { useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { useTranslation } from "react-i18next";
import { maskAccountNumber } from "@/lib/account-number";
import { AccountType } from "@/lib/constants";
import { newAccountSchema } from "@/lib/schemas";
import type { Account, Institution, TrackingMode } from "@/lib/types";
import {
  useSpendingSettings,
  useSpendingSettingsMutation,
} from "@/features/spending/hooks/use-spending-settings";
import { isSpendingAccountType } from "@/features/spending/lib/constants";
import {
  connectionId,
  institutionName,
  isPendingReview,
  NEW_ACCOUNTS_TOAST_ID,
} from "../lib/account-review";
import { getConnectionName } from "../lib/connect-overview";
import type { BrokerConnection, BrokerConnectionBrokerage } from "../types";
import { BrokerageLogo } from "./brokerage-logo";

interface AccountSetup {
  name: string;
  group: string;
  trackingMode: TrackingMode;
}

/** The accounts that came through one broker connection. */
interface AccountGroup {
  key: string;
  name: string;
  connection?: BrokerConnection;
  /** Logo source: the connection's brokerage, or the logo broker sync stored locally. */
  brokerage?: BrokerConnectionBrokerage;
  accounts: Account[];
}

interface AccountReviewListProps {
  /** Synced accounts waiting for a review. */
  accounts: Account[];
  /** Broker connections, for each group's logo and known limitations. */
  connections?: BrokerConnection[];
  /** Local platforms: their stored logo is used when the connection is not loaded. */
  platforms?: Institution[];
  /** Called when the user finishes saving or keeping defaults. */
  onDone: () => void;
  /** Called when the user chooses "Not now". Defaults to `onDone`. */
  onDismiss?: () => void;
}

// The cloud sends short phrases; they are read here as sentences.
const asSentence = (phrase: string) => (/[.!?]$/.test(phrase) ? phrase : `${phrase}.`);

const TRACKING_MODES: { value: TrackingMode; labelKey: string; helpKey: string }[] = [
  {
    value: "HOLDINGS",
    labelKey: "connect:newAccounts.holdings",
    helpKey: "connect:newAccounts.holdingsHelp",
  },
  {
    value: "TRANSACTIONS",
    labelKey: "connect:newAccounts.transactions",
    helpKey: "connect:newAccounts.transactionsHelp",
  },
];

const TRACKING_MODES_DOCS_URL = "https://wealthfolio.app/docs/concepts/tracking-modes/";

/** What each tracking mode means for a synced account; opens on click so touch works. */
function TrackingModeInfo() {
  const { t } = useTranslation();
  return (
    <Popover>
      <PopoverTrigger
        render={
          <Button
            variant="ghost"
            size="icon"
            className="text-muted-foreground hover:text-foreground size-4 rounded-full p-0"
          />
        }
      >
        <Icons.Info className="size-3" />
        <span className="sr-only">
          {t("common:component.more_info_about", {
            label: t("connect:newAccounts.trackingMode"),
          })}
        </span>
      </PopoverTrigger>
      <PopoverContent className="w-72 space-y-2 text-xs" side="bottom" align="start">
        {TRACKING_MODES.map((mode) => (
          <p key={mode.value}>
            <span className="font-medium">{t(mode.labelKey)}</span>
            {": "}
            <span className="text-muted-foreground">{t(mode.helpKey)}</span>
          </p>
        ))}
        <p className="text-muted-foreground">
          {t("connect:newAccounts.trackingModeChangeLater")}{" "}
          <ExternalLink
            href={TRACKING_MODES_DOCS_URL}
            target="_blank"
            rel="noopener noreferrer"
            className="hover:text-foreground underline"
          >
            {t("settings:accounts.form_learn_more")}
          </ExternalLink>
        </p>
      </PopoverContent>
    </Popover>
  );
}

const NO_CONNECTIONS: BrokerConnection[] = [];
const NO_PLATFORMS: Institution[] = [];

const ACCOUNT_TYPE_LABEL_KEYS: Record<string, string> = {
  [AccountType.SECURITIES]: "settings:accounts_form_type_securities",
  [AccountType.CASH]: "settings:accounts_form_type_cash",
  [AccountType.CREDIT_CARD]: "settings:accounts_form_type_credit_card",
  [AccountType.CRYPTOCURRENCY]: "settings:accounts_form_type_crypto",
};

/** A credit card always syncs transactions; the backend rejects Holdings for it. */
function isCreditCard(account: Account): boolean {
  return account.accountType === AccountType.CREDIT_CARD;
}

/** An emptied name field keeps the stored name, which the row goes on showing. */
function nameToSave(account: Account, setup: AccountSetup): string {
  return setup.name.trim() ? setup.name : account.name;
}

/** The account form's name rule, for a name the user changed; a broker's name is kept as sent. */
function nameErrorKey(account: Account, setup: AccountSetup): string | null {
  const name = nameToSave(account, setup);
  if (name === account.name) return null;
  const result = newAccountSchema.shape.name.safeParse(name);
  return result.success ? null : (result.error.issues[0]?.message ?? null);
}

/** Newly synced accounts, one card per broker connection, with what the user can change. */
export function AccountReviewList({
  accounts,
  connections = NO_CONNECTIONS,
  platforms = NO_PLATFORMS,
  onDone,
  onDismiss,
}: AccountReviewListProps) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const [isSaving, setIsSaving] = useState(false);
  const { isEnabled: isSpendingEnabled, accountIds: spendingAccountIds } = useSpendingSettings();
  const spendingMutation = useSpendingSettingsMutation({ silent: true });

  // Only what the user changed here; the rest follows the accounts as they are stored.
  const [edits, setEdits] = useState<Record<string, Partial<AccountSetup>>>({});
  const [spendingChoices, setSpendingChoices] = useState<Record<string, boolean>>({});
  const [expandedIds, setExpandedIds] = useState<Set<string>>(new Set());
  const [triedSave, setTriedSave] = useState(false);

  const setupFor = (acc: Account): AccountSetup => ({
    name: acc.name,
    group: acc.group ?? "",
    // An account synced with a mode keeps it; one without starts on Transactions.
    trackingMode: acc.trackingMode === "NOT_SET" ? "TRANSACTIONS" : acc.trackingMode,
    ...edits[acc.id],
  });

  const hasUnsetAccounts = accounts.some((acc) => acc.trackingMode === "NOT_SET");
  const pendingAccounts = accounts.filter(isPendingReview);

  const groups = useMemo(() => {
    const connectionsById = new Map(connections.map((connection) => [connection.id, connection]));
    const logoByPlatformId = new Map(platforms.map((platform) => [platform.id, platform.logoUrl]));
    const fallbackName = t("connect:accounts.brokerFallback");
    const byKey = new Map<string, AccountGroup>();
    accounts.forEach((acc) => {
      const connection = connectionsById.get(connectionId(acc) ?? "");
      const name = connection
        ? getConnectionName(connection, fallbackName)
        : (institutionName(acc) ?? fallbackName);
      const key = connection?.id ?? name;
      const group = byKey.get(key) ?? { key, name, connection, accounts: [] };
      const storedLogo = logoByPlatformId.get(acc.platformId ?? "");
      byKey.set(key, {
        ...group,
        brokerage:
          group.brokerage ??
          connection?.brokerage ??
          (storedLogo ? { aws_s3_logo_url: storedLogo } : undefined),
        accounts: [...group.accounts, acc],
      });
    });
    return [...byKey.values()];
  }, [accounts, connections, platforms, t]);

  const updateSetup = (accountId: string, field: keyof AccountSetup, value: string) => {
    setEdits((prev) => ({
      ...prev,
      [accountId]: { ...prev[accountId], [field]: value },
    }));
  };

  const toggleExpanded = (accountId: string) => {
    setExpandedIds((prev) => {
      const next = new Set(prev);
      if (next.has(accountId)) next.delete(accountId);
      else next.add(accountId);
      return next;
    });
  };

  const isInSpending = (accountId: string) =>
    spendingChoices[accountId] ?? spendingAccountIds.includes(accountId);

  const saveAccount = (acc: Account, setup: AccountSetup) =>
    updateAccount({
      id: acc.id,
      name: nameToSave(acc, setup),
      accountType: acc.accountType,
      currency: acc.currency,
      // Left out, the stored group stays; null clears it.
      ...(setup.group !== (acc.group ?? "") ? { group: setup.group || null } : {}),
      isDefault: acc.isDefault,
      isActive: acc.isActive,
      isArchived: acc.isArchived,
      trackingMode: setup.trackingMode,
      // Saving is the review. The mark is removed from the stored metadata, so a
      // change made elsewhere since this page loaded is kept.
      ...(isPendingReview(acc) ? { clearPendingReview: true } : {}),
    });

  const finish = (syncStarts: boolean) => {
    // The toast that announced these accounts has nothing left to open.
    toast.dismiss(NEW_ACCOUNTS_TOAST_ID);
    onDone();
    void queryClient.invalidateQueries();

    if (syncStarts) {
      toast.success(t("connect:newAccounts.configured"), {
        description: t("connect:newAccounts.configuredDescription"),
      });
    } else {
      toast.success(t("connect:newAccounts.reviewed"));
    }
  };

  const handleSave = async () => {
    const invalidNames = accounts.filter((acc) => nameErrorKey(acc, setupFor(acc)));
    if (invalidNames.length > 0) {
      setTriedSave(true);
      setExpandedIds((prev) => new Set([...prev, ...invalidNames.map((acc) => acc.id)]));
      return;
    }
    setIsSaving(true);
    try {
      // Spending goes first: saving an account clears its mark, which takes it off this
      // list, so a failed Spending write must still leave the account here to retry.
      const reviewedIds = new Set(accounts.map((acc) => acc.id));
      const nextSpendingIds = [
        ...spendingAccountIds.filter((id) => !reviewedIds.has(id) || isInSpending(id)),
        ...accounts
          .filter((acc) => !spendingAccountIds.includes(acc.id) && isInSpending(acc.id))
          .map((acc) => acc.id),
      ];
      if (
        nextSpendingIds.length !== spendingAccountIds.length ||
        nextSpendingIds.some((id) => !spendingAccountIds.includes(id))
      ) {
        await spendingMutation.mutateAsync({ accountIds: nextSpendingIds });
      }

      let syncStarts = false;
      for (const acc of accounts) {
        const setup = setupFor(acc);
        const modeChanged = setup.trackingMode !== acc.trackingMode;
        const detailsChanged =
          nameToSave(acc, setup) !== acc.name || setup.group !== (acc.group ?? "");
        // An account that is unchanged and already reviewed is left alone.
        if (!modeChanged && !detailsChanged && !isPendingReview(acc)) continue;

        await saveAccount(acc, setup);
        // Saving a first tracking mode, or a switch to Transactions, makes the backend start
        // a broker sync. A switch back to Holdings waits for the next one.
        syncStarts ||=
          modeChanged && (acc.trackingMode === "NOT_SET" || setup.trackingMode === "TRANSACTIONS");
      }

      finish(syncStarts);
    } catch (error) {
      toast.error(t("connect:newAccounts.saveFailed"), {
        description: String(error),
      });
    } finally {
      setIsSaving(false);
    }
  };

  const handleKeepDefaults = async () => {
    setIsSaving(true);
    try {
      for (const acc of pendingAccounts) {
        await saveAccount(acc, {
          name: acc.name,
          group: acc.group ?? "",
          trackingMode: acc.trackingMode,
        });
      }
      finish(false);
    } catch (error) {
      toast.error(t("connect:newAccounts.saveFailed"), {
        description: String(error),
      });
    } finally {
      setIsSaving(false);
    }
  };

  return (
    <div className="space-y-4">
      {/* A save writes what was chosen at the click, so nothing changes until it is done. */}
      <fieldset disabled={isSaving} className="min-w-0 space-y-4">
        {groups.map((group) => {
          const limitations = group.connection?.known_limitations ?? [];
          return (
            <Card key={group.key} className="overflow-hidden">
              <section aria-label={group.name}>
                <div className="flex min-h-14 items-center gap-3 border-b px-4 py-2">
                  <BrokerageLogo brokerage={group.brokerage} name={group.name} />
                  <div className="min-w-0 flex-1">
                    <h2 dir="auto" className="truncate text-base font-semibold rtl:text-right">
                      {group.name}
                    </h2>
                    <p className="text-muted-foreground text-xs">
                      {t("connect:connections.accountCount", { count: group.accounts.length })}
                    </p>
                  </div>
                </div>

                {limitations.length > 0 && (
                  <div className="border-info-subtle-foreground/12 bg-info-subtle/60 flex items-start gap-3 border-b px-4 py-3 text-sm">
                    <span className="text-info-subtle-foreground flex h-5 w-9 shrink-0 items-center justify-center">
                      <InfoIcon weight="fill" className="size-4" aria-hidden="true" />
                    </span>
                    <p className="min-w-0">
                      <span className="text-info-subtle-foreground font-medium">
                        {t("connect:newAccounts.limitationsFor", { broker: group.name })}
                      </span>{" "}
                      <bdi>{limitations.map(asSentence).join(" ")}</bdi>
                    </p>
                  </div>
                )}

                <ul className="divide-y">
                  {group.accounts.map((acc) => {
                    const setup = setupFor(acc);
                    const creditCard = isCreditCard(acc);
                    const expanded = expandedIds.has(acc.id);
                    // Shown once Save has been tried, as the account form does.
                    const nameError = triedSave ? nameErrorKey(acc, setup) : null;
                    const typeLabelKey = ACCOUNT_TYPE_LABEL_KEYS[acc.accountType];
                    const maskedNumber = maskAccountNumber(acc.accountNumber);
                    const impact = creditCard
                      ? t("connect:newAccounts.cardImpact")
                      : setup.trackingMode === "HOLDINGS"
                        ? t("connect:newAccounts.holdingsImpact")
                        : t("connect:newAccounts.transactionsImpact");
                    // Leaving Holdings rebuilds the account from its activities.
                    const switchingToTransactions =
                      acc.trackingMode === "HOLDINGS" && setup.trackingMode === "TRANSACTIONS";

                    return (
                      <li key={acc.id} className="px-4 py-3">
                        <div className="grid grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-3 gap-y-2.5 sm:grid-cols-[auto_minmax(0,1fr)_auto_auto]">
                          <AccountTypeIconTile
                            accountType={acc.accountType}
                            className="size-9 rounded-lg [&>svg]:size-4.5"
                          />
                          <div className="min-w-0">
                            <p className="flex items-baseline gap-2 text-sm font-medium">
                              <span dir="auto" className="truncate rtl:text-right">
                                {setup.name || acc.name}
                              </span>
                              {maskedNumber && (
                                <span
                                  dir="ltr"
                                  className="text-muted-foreground shrink-0 text-xs font-normal tabular-nums"
                                >
                                  {maskedNumber}
                                </span>
                              )}
                            </p>
                            <p className="text-muted-foreground truncate text-xs">
                              {typeLabelKey ? `${t(typeLabelKey)} · ${impact}` : impact}
                            </p>
                          </div>

                          <div className="order-3 col-span-2 col-start-2 flex flex-wrap items-center justify-between gap-x-4 gap-y-2 empty:hidden sm:order-none sm:col-span-1 sm:col-start-auto sm:flex-col sm:items-end">
                            {!creditCard && (
                              <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
                                <span className="text-muted-foreground flex items-center gap-1 text-xs">
                                  <span aria-hidden>{t("connect:newAccounts.trackingMode")}</span>
                                  <TrackingModeInfo />
                                </span>
                                <RadioGroup
                                  value={setup.trackingMode}
                                  onValueChange={(value) =>
                                    updateSetup(acc.id, "trackingMode", value as TrackingMode)
                                  }
                                  disabled={isSaving}
                                  aria-label={`${t("connect:newAccounts.trackingMode")} — ${acc.name}`}
                                  className="flex items-center gap-4"
                                >
                                  {TRACKING_MODES.map((mode) => (
                                    <label
                                      key={mode.value}
                                      className="flex cursor-pointer items-center gap-2 text-sm"
                                    >
                                      <RadioGroupItem value={mode.value} />
                                      {t(mode.labelKey)}
                                    </label>
                                  ))}
                                </RadioGroup>
                              </div>
                            )}
                            {isSpendingEnabled && isSpendingAccountType(acc.accountType) && (
                              <label className="text-muted-foreground flex cursor-pointer items-center gap-2 text-xs">
                                {t("connect:newAccounts.trackInSpending")}
                                <Switch
                                  size="sm"
                                  checked={isInSpending(acc.id)}
                                  onCheckedChange={(checked) =>
                                    setSpendingChoices((prev) => ({ ...prev, [acc.id]: checked }))
                                  }
                                />
                              </label>
                            )}
                          </div>

                          <Button
                            variant="ghost"
                            size="icon"
                            className="order-2 size-8 shrink-0 sm:order-none"
                            aria-expanded={expanded}
                            aria-label={t("connect:newAccounts.editDetails", { name: acc.name })}
                            onClick={() => toggleExpanded(acc.id)}
                          >
                            <Icons.ChevronDown
                              className={cn(
                                "size-4 transition-transform",
                                expanded && "rotate-180",
                              )}
                            />
                          </Button>
                        </div>

                        {switchingToTransactions && (
                          <Alert
                            role="note"
                            variant="warning"
                            className="animate-in fade-in slide-in-from-top-1 mt-3 sm:ms-12 sm:w-auto"
                          >
                            <WarningIcon weight="fill" aria-hidden="true" />
                            <AlertTitle>{t("connect:newAccounts.ledgerTitle")}</AlertTitle>
                            <AlertDescription>
                              {t("connect:newAccounts.ledgerBody")}
                            </AlertDescription>
                          </Alert>
                        )}

                        {expanded && (
                          <div className="grid gap-4 pt-3 pb-1 sm:ms-12 sm:grid-cols-2">
                            <div className="space-y-2">
                              <Label htmlFor={`name-${acc.id}`}>
                                {t("connect:newAccounts.accountName")}
                              </Label>
                              <Input
                                id={`name-${acc.id}`}
                                value={setup.name}
                                onChange={(e) => updateSetup(acc.id, "name", e.target.value)}
                                aria-invalid={nameError ? true : undefined}
                                aria-describedby={nameError ? `name-error-${acc.id}` : undefined}
                              />
                              {nameError && (
                                <p id={`name-error-${acc.id}`} className="text-destructive text-xs">
                                  {t(nameError)}
                                </p>
                              )}
                            </div>
                            <div className="space-y-2">
                              <Label htmlFor={`group-${acc.id}`}>
                                {t("connect:newAccounts.group")}
                              </Label>
                              <Input
                                id={`group-${acc.id}`}
                                value={setup.group}
                                placeholder={t("connect:newAccounts.groupPlaceholder")}
                                onChange={(e) => updateSetup(acc.id, "group", e.target.value)}
                              />
                            </div>
                          </div>
                        )}
                      </li>
                    );
                  })}
                </ul>
              </section>
            </Card>
          );
        })}
      </fieldset>

      <div className="flex flex-col-reverse gap-2 pt-2 sm:flex-row sm:justify-end">
        <Button variant="ghost" onClick={onDismiss ?? onDone} disabled={isSaving}>
          {t("connect:newAccounts.notNow")}
        </Button>
        {pendingAccounts.length > 0 && (
          <Button variant="outline" onClick={handleKeepDefaults} disabled={isSaving}>
            {t("connect:newAccounts.keepDefaults")}
          </Button>
        )}
        <Button onClick={handleSave} disabled={isSaving}>
          {isSaving ? (
            <>
              <Spinner className="me-2 h-4 w-4" />
              {t("connect:newAccounts.saving")}
            </>
          ) : hasUnsetAccounts ? (
            t("connect:newAccounts.saveAndSync")
          ) : (
            t("connect:newAccounts.save")
          )}
        </Button>
      </div>
    </div>
  );
}
