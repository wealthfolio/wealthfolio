import { updateAccount } from "@/adapters";
import { AccountTypeIconTile } from "@/components/account-type-icon";
import { ExternalLink } from "@/components/external-link";
import {
  useSpendingSettings,
  useSpendingSettingsMutation,
} from "@/features/spending/hooks/use-spending-settings";
import { isSpendingAccountType } from "@/features/spending/lib/constants";
import { invalidateSpendingCaches } from "@/features/spending/lib/invalidation";
import { maskAccountNumber } from "@/lib/account-number";
import { backendError, backendErrorText } from "@/lib/backend-error";
import { AccountType } from "@/lib/constants";
import { QueryKeys } from "@/lib/query-keys";
import { newAccountSchema } from "@/lib/schemas";
import type { Account, Institution, TrackingMode } from "@/lib/types";
import { cn } from "@/lib/utils";
import { InfoIcon } from "@phosphor-icons/react/dist/csr/Info";
import { WarningIcon } from "@phosphor-icons/react/dist/csr/Warning";
import { useQueryClient } from "@tanstack/react-query";
import {
  RadioGroup,
  RadioGroupItem,
  ResponsiveSelect,
  type ResponsiveSelectOption,
  Spinner,
  Switch,
} from "@wealthfolio/ui";
import { Alert, AlertDescription, AlertTitle } from "@wealthfolio/ui/components/ui/alert";
import { Badge } from "@wealthfolio/ui/components/ui/badge";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Card } from "@wealthfolio/ui/components/ui/card";
import { Checkbox } from "@wealthfolio/ui/components/ui/checkbox";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Input } from "@wealthfolio/ui/components/ui/input";
import { Label } from "@wealthfolio/ui/components/ui/label";
import { Popover, PopoverContent, PopoverTrigger } from "@wealthfolio/ui/components/ui/popover";
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { usePreviewBrokerRelink } from "../hooks/use-broker-relink";
import {
  connectionId,
  institutionName,
  isPendingReview,
  NEW_ACCOUNTS_TOAST_ID,
  PENDING_RELINKS_TOAST_ID,
} from "../lib/account-review";
import { getConnectionName } from "../lib/connect-overview";
import { eligibleLocalAccountsForRelink, type RelinkTargetOption } from "../lib/relink-duplicate";
import { resolveBrokerRelink, syncBrokerData } from "../services/broker-service";
import type {
  BrokerAccount,
  BrokerConnection,
  BrokerConnectionBrokerage,
  BrokerRelinkMatchReason,
  BrokerRelinkPreview,
  PendingBrokerRelink,
  ResolveBrokerRelinkRequest,
} from "../types";
import { BrokerageLogo } from "./brokerage-logo";

const NEW_ACCOUNT_VALUE = "__new_account__";
const SKIP_ACCOUNT_VALUE = "__skip_account__";

const NO_ACCOUNTS: Account[] = [];
const NO_RELINKS: PendingBrokerRelink[] = [];
const NO_CONNECTIONS: BrokerConnection[] = [];
const NO_PLATFORMS: Institution[] = [];
const NO_BROKER_ACCOUNTS: BrokerAccount[] = [];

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

const ACCOUNT_TYPE_LABEL_KEYS: Record<string, string> = {
  [AccountType.SECURITIES]: "settings:accounts_form_type_securities",
  [AccountType.CASH]: "settings:accounts_form_type_cash",
  [AccountType.CREDIT_CARD]: "settings:accounts_form_type_credit_card",
  [AccountType.CRYPTOCURRENCY]: "settings:accounts_form_type_crypto",
};

interface AccountSetup {
  name: string;
  group: string;
  trackingMode: TrackingMode;
}

interface RelinkDraft {
  selection?: string;
  replaceExistingBinding?: boolean;
  startDate?: string;
}

interface CreatedRelinkAccount {
  id: string;
  isActive: boolean;
  defaultTrackingMode: TrackingMode;
  defaultSpending: boolean;
}

export interface ReviewListSummary {
  totalCount: number;
  readyCount: number;
  undecidedCount: number;
}

type ReviewRow =
  | { kind: "relink"; key: string; pending: PendingBrokerRelink }
  | { kind: "account"; key: string; account: Account };

/** Accounts and pending matches that came through one broker connection. */
interface AccountGroup {
  key: string;
  name: string;
  connection?: BrokerConnection;
  /** Logo source: the connection's brokerage, or the logo broker sync stored locally. */
  brokerage?: BrokerConnectionBrokerage;
  rows: ReviewRow[];
}

export interface AccountReviewListProps {
  /** Synced accounts already created locally and waiting for review. */
  accounts: Account[];
  /** Newly discovered broker accounts held for matching before creation. */
  pendingRelinks?: PendingBrokerRelink[];
  /** All local accounts (including archived), for building link targets. */
  localAccounts?: Account[];
  /** Remote broker accounts, for active connection status and closed-account detection. */
  brokerAccounts?: BrokerAccount[];
  /** Broker connections, for each group's logo and known limitations. */
  connections?: BrokerConnection[];
  /** Local platforms: their stored logo is used when the connection is not loaded. */
  platforms?: Institution[];
  /** Only Connect v2 in-app management supports skipping/excluding an account directly. */
  canManageConnections?: boolean;
  /** Called when all rows are resolved without errors or undecided items. */
  onDone: () => void;
  /** Called when the user chooses "Not now". Defaults to `onDone`. */
  onDismiss?: () => void;
  /** Live counts so the page header reflects remaining and undecided rows. */
  onSummaryChange?: (summary: ReviewListSummary) => void;
}

// The cloud sends short phrases; they are read here as sentences.
const asSentence = (phrase: string) => (/[.!?]$/.test(phrase) ? phrase : `${phrase}.`);

// A full broker sync, such as the one an earlier save started, refuses matches while it runs.
const BUSY_RETRY_MS = 1_500;
const BUSY_WAIT_MS = 60_000;

/** Resolves a match, waiting for a running broker sync until `deadline` instead of failing. */
async function resolveWhenFree(request: ResolveBrokerRelinkRequest, deadline: number) {
  for (;;) {
    try {
      return await resolveBrokerRelink(request);
    } catch (error) {
      if (backendError(error)?.errorCode !== "PROFILE_BUSY" || Date.now() >= deadline) throw error;
      await new Promise((resolve) => setTimeout(resolve, BUSY_RETRY_MS));
    }
  }
}

const relinkRowKey = (providerAccountId: string) => `relink:${providerAccountId}`;

function isCreditCardType(accountType: string): boolean {
  return accountType === AccountType.CREDIT_CARD;
}

function defaultTrackingModeForType(accountType: string): TrackingMode {
  return isCreditCardType(accountType) ? "TRANSACTIONS" : "HOLDINGS";
}

function normalizeAccountType(accountType: string): Account["accountType"] {
  switch (accountType) {
    case AccountType.CASH:
    case AccountType.CREDIT_CARD:
    case AccountType.CRYPTOCURRENCY:
    case AccountType.SECURITIES:
      return accountType;
    default:
      return AccountType.SECURITIES;
  }
}

function matchReasonKey(reason: BrokerRelinkMatchReason): string {
  switch (reason) {
    case "institution_account_id":
      return "connect:relink.matchReason.institutionAccountId";
    case "institution_and_number":
      return "connect:relink.matchReason.institutionAndNumber";
    case "disconnected_institution_and_type":
      return "connect:relink.matchReason.disconnectedInstitutionAndType";
  }
}

function formatError(error: unknown, t: ReturnType<typeof useTranslation>["t"]): string {
  const normalized = backendError(error);
  if (normalized && normalized.errorCode !== "internal_error") {
    return backendErrorText(normalized, t);
  }
  if (error instanceof Error && error.message.trim()) {
    return error.message;
  }
  return t("connect:errors.unknown");
}

/** An emptied name field keeps the stored/default name, which the row goes on showing. */
function resolveNameToSave(defaultName: string, setup: AccountSetup): string {
  return setup.name.trim() ? setup.name : defaultName;
}

/** The account form's name rule, for a name the user changed; a broker's name is kept as sent. */
function nameErrorKey(defaultName: string, setup: AccountSetup): string | null {
  const name = resolveNameToSave(defaultName, setup);
  if (name === defaultName) return null;
  const result = newAccountSchema.shape.name.safeParse(name);
  return result.success ? null : (result.error.issues[0]?.message ?? null);
}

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

function RelinkPreviewPanel({ preview }: { preview: BrokerRelinkPreview }) {
  const { t } = useTranslation();

  return (
    <div
      className="bg-muted/30 space-y-2 rounded-lg border p-3 text-xs"
      data-testid={`relink-preview-${preview.providerAccountId}`}
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="text-foreground font-medium">
          {t("connect:relink.previewHeading", { name: preview.targetAccountName })}
        </span>
        <Badge variant="outline" className="text-2xs">
          {preview.trackingMode === "HOLDINGS"
            ? t("connect:newAccounts.holdings")
            : t("connect:newAccounts.transactions")}
        </Badge>
      </div>

      {!preview.providerReady ? (
        <p className="text-muted-foreground leading-relaxed">
          {t("connect:relink.previewNotReady")}
        </p>
      ) : preview.trackingMode === "HOLDINGS" ? (
        <p className="text-muted-foreground leading-relaxed">
          {t("connect:relink.previewHoldingsNote")}
          {preview.retainedOlderHistoryCount > 0 && (
            <>
              {" "}
              {t("connect:relink.retainedOlderCount", {
                count: preview.retainedOlderHistoryCount,
              })}
            </>
          )}
        </p>
      ) : (
        <div className="space-y-1.5">
          <ul className="space-y-1">
            <li className="flex items-center gap-2">
              <Icons.Check className="text-success size-3.5 shrink-0" aria-hidden="true" />
              <span>
                {t("connect:relink.matchedExistingCount", {
                  count: preview.matchedExistingCount,
                })}
              </span>
            </li>
            <li className="flex items-center gap-2">
              <Icons.Plus className="text-primary size-3.5 shrink-0" aria-hidden="true" />
              <span>
                {t("connect:relink.newTransactionsCount", { count: preview.newActivitiesCount })}
              </span>
            </li>
            {preview.preservedUserEditsCount > 0 && (
              <li className="flex items-center gap-2">
                <Icons.ShieldCheck className="text-success size-3.5 shrink-0" aria-hidden="true" />
                <span>
                  {t("connect:relink.preservedEditsCount", {
                    count: preview.preservedUserEditsCount,
                  })}
                </span>
              </li>
            )}
            {preview.retainedOlderHistoryCount > 0 && (
              <li className="flex items-center gap-2">
                <Icons.Clock
                  className="text-muted-foreground size-3.5 shrink-0"
                  aria-hidden="true"
                />
                <span>
                  {t("connect:relink.retainedOlderCount", {
                    count: preview.retainedOlderHistoryCount,
                  })}
                </span>
              </li>
            )}
          </ul>
          {preview.ambiguousDuplicatesCount > 0 && (
            <div className="bg-warning-subtle/50 text-warning-subtle-foreground flex items-center gap-2 rounded-md px-2.5 py-1.5 font-medium">
              <Icons.AlertTriangle className="size-3.5 shrink-0" aria-hidden="true" />
              <span>
                {t("connect:relink.possibleDuplicatesCount", {
                  count: preview.ambiguousDuplicatesCount,
                })}
              </span>
            </div>
          )}
        </div>
      )}

      {preview.coverageGapWarning && (
        <Alert variant="warning" className="py-2">
          <Icons.AlertTriangle className="size-3.5" aria-hidden="true" />
          <AlertDescription className="text-xs leading-relaxed">
            {preview.coverageGapWarning}
          </AlertDescription>
        </Alert>
      )}
    </div>
  );
}

/**
 * Unified list of synced accounts and pending broker matches, one card per broker connection.
 */
export function AccountReviewList({
  accounts,
  pendingRelinks = NO_RELINKS,
  localAccounts = NO_ACCOUNTS,
  brokerAccounts = NO_BROKER_ACCOUNTS,
  connections = NO_CONNECTIONS,
  platforms = NO_PLATFORMS,
  canManageConnections = false,
  onDone,
  onDismiss,
  onSummaryChange,
}: AccountReviewListProps) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const previewMutation = usePreviewBrokerRelink();
  const { isEnabled: isSpendingEnabled, accountIds: spendingAccountIds } = useSpendingSettings();
  const spendingMutation = useSpendingSettingsMutation({ silent: true });

  const [isSaving, setIsSaving] = useState(false);
  const [relinkDrafts, setRelinkDrafts] = useState<Record<string, RelinkDraft>>({});
  const [edits, setEdits] = useState<Record<string, Partial<AccountSetup>>>({});
  const [spendingChoices, setSpendingChoices] = useState<Record<string, boolean>>({});
  const [expandedIds, setExpandedIds] = useState<Set<string>>(() => new Set());
  const [triedSave, setTriedSave] = useState(false);
  const [rowErrors, setRowErrors] = useState<Record<string, string>>({});
  const [completedKeys, setCompletedKeys] = useState<Set<string>>(() => new Set());
  const [createdByProviderId, setCreatedByProviderId] = useState<
    Record<string, CreatedRelinkAccount>
  >({});
  const createdByProviderIdRef = useRef<Record<string, CreatedRelinkAccount>>({});

  const [previews, setPreviews] = useState<Record<string, BrokerRelinkPreview>>({});
  const [previewingIds, setPreviewingIds] = useState<Set<string>>(() => new Set());
  const previewSeqRef = useRef<Record<string, number>>({});

  const activeProviderAccountIds = useMemo(() => {
    const ids = new Set<string>();
    for (const brokerAccount of brokerAccounts) {
      const id = brokerAccount.id?.trim();
      if (id) ids.add(id);
    }
    return ids;
  }, [brokerAccounts]);

  const brokerAccountById = useMemo(() => {
    const map = new Map<string, BrokerAccount>();
    for (const ba of brokerAccounts) {
      if (ba.id) map.set(ba.id, ba);
    }
    return map;
  }, [brokerAccounts]);

  const accountIdSet = useMemo(() => new Set(accounts.map((acc) => acc.id)), [accounts]);

  const visibleAccounts = useMemo(
    () => accounts.filter((acc) => !completedKeys.has(acc.id)),
    [accounts, completedKeys],
  );

  // If a create_new row succeeded in a prior attempt and its refetched Account is now
  // present in `accounts`, let the Account row own it (carrying over edits and error).
  const visiblePendingRelinks = useMemo(
    () =>
      pendingRelinks.filter((pending) => {
        const key = relinkRowKey(pending.providerAccountId);
        if (completedKeys.has(key)) return false;
        const created = createdByProviderId[pending.providerAccountId];
        if (created && accountIdSet.has(created.id)) return false;
        return true;
      }),
    [pendingRelinks, completedKeys, createdByProviderId, accountIdSet],
  );

  const eligibleByProviderId = useMemo(() => {
    const map = new Map<string, RelinkTargetOption[]>();
    for (const pending of visiblePendingRelinks) {
      map.set(
        pending.providerAccountId,
        eligibleLocalAccountsForRelink(pending, localAccounts, activeProviderAccountIds),
      );
    }
    return map;
  }, [visiblePendingRelinks, localAccounts, activeProviderAccountIds]);

  // Preselect only unambiguous recommendedAccountId values, never assigning the same
  // local account to two pending rows.
  const defaultSelectionByProviderId = useMemo(() => {
    const defaults = new Map<string, string>();
    const claimed = new Set<string>();
    for (const pending of visiblePendingRelinks) {
      const options = eligibleByProviderId.get(pending.providerAccountId) ?? [];
      if (
        pending.recommendedAccountId &&
        !claimed.has(pending.recommendedAccountId) &&
        options.some((opt) => opt.localAccountId === pending.recommendedAccountId)
      ) {
        defaults.set(pending.providerAccountId, pending.recommendedAccountId);
        claimed.add(pending.recommendedAccountId);
      } else {
        defaults.set(pending.providerAccountId, "");
      }
    }
    return defaults;
  }, [visiblePendingRelinks, eligibleByProviderId]);

  const selectionForRelink = (pending: PendingBrokerRelink): string => {
    if (createdByProviderId[pending.providerAccountId]) {
      return NEW_ACCOUNT_VALUE;
    }
    const draft = relinkDrafts[pending.providerAccountId];
    if (draft && draft.selection !== undefined) {
      return draft.selection;
    }
    return defaultSelectionByProviderId.get(pending.providerAccountId) ?? "";
  };

  // Track which local account IDs are currently claimed by each pending relink row.
  const claimedTargetOwner = useMemo(() => {
    const map = new Map<string, string>();
    for (const pending of visiblePendingRelinks) {
      const sel =
        createdByProviderId[pending.providerAccountId] !== undefined
          ? NEW_ACCOUNT_VALUE
          : relinkDrafts[pending.providerAccountId]?.selection !== undefined
            ? (relinkDrafts[pending.providerAccountId]?.selection ?? "")
            : (defaultSelectionByProviderId.get(pending.providerAccountId) ?? "");
      if (sel && sel !== NEW_ACCOUNT_VALUE && sel !== SKIP_ACCOUNT_VALUE) {
        map.set(sel, pending.providerAccountId);
      }
    }
    return map;
  }, [visiblePendingRelinks, createdByProviderId, relinkDrafts, defaultSelectionByProviderId]);

  const isRelinkRowReady = (pending: PendingBrokerRelink): boolean => {
    const sel = selectionForRelink(pending);
    if (!sel) return false;
    if (sel === NEW_ACCOUNT_VALUE || sel === SKIP_ACCOUNT_VALUE) return true;
    const options = eligibleByProviderId.get(pending.providerAccountId) ?? [];
    const target = options.find((opt) => opt.localAccountId === sel);
    if (!target) return false;
    if (target.isCurrentlyConnected) {
      return relinkDrafts[pending.providerAccountId]?.replaceExistingBinding === true;
    }
    return true;
  };

  const setupForAccount = (acc: Account): AccountSetup => ({
    name: acc.name,
    group: acc.group ?? "",
    // An account synced with a mode keeps it; one without starts on Transactions.
    trackingMode: acc.trackingMode === "NOT_SET" ? "TRANSACTIONS" : acc.trackingMode,
    ...edits[acc.id],
  });

  const setupForNewRelink = (pending: PendingBrokerRelink): AccountSetup => {
    const key = relinkRowKey(pending.providerAccountId);
    return {
      name: pending.name,
      group: "",
      trackingMode: defaultTrackingModeForType(pending.accountType),
      ...edits[key],
    };
  };

  const isAccountInSpending = (accountId: string) =>
    spendingChoices[accountId] ?? spendingAccountIds.includes(accountId);

  const isNewRelinkInSpending = (pending: PendingBrokerRelink) => {
    const key = relinkRowKey(pending.providerAccountId);
    const defaultIncluded = isCreditCardType(pending.accountType);
    return spendingChoices[key] ?? defaultIncluded;
  };

  const groups = useMemo(() => {
    const connectionsById = new Map(connections.map((connection) => [connection.id, connection]));
    const logoByPlatformId = new Map(platforms.map((platform) => [platform.id, platform.logoUrl]));
    const fallbackName = t("connect:accounts.brokerFallback");
    const byKey = new Map<string, AccountGroup>();

    const addRowToGroup = (
      connId: string | undefined,
      instName: string | undefined,
      platformId: string | null | undefined,
      row: ReviewRow,
    ) => {
      const connection = connectionsById.get(connId ?? "");
      const name = connection
        ? getConnectionName(connection, fallbackName)
        : instName?.trim() || fallbackName;
      const key = connection?.id ?? name;
      const existing = byKey.get(key) ?? { key, name, connection, rows: [] };
      const storedLogo = logoByPlatformId.get(platformId ?? "");
      byKey.set(key, {
        ...existing,
        brokerage:
          existing.brokerage ??
          connection?.brokerage ??
          (storedLogo ? { aws_s3_logo_url: storedLogo } : undefined),
        rows: [...existing.rows, row],
      });
    };

    // Place pending relinks that start undecided first so rows needing an answer are
    // immediately visible at the top of each broker card, keeping order stable while editing.
    const orderedRelinks = [...visiblePendingRelinks].sort((a, b) => {
      const aDefault = defaultSelectionByProviderId.get(a.providerAccountId) ? 1 : 0;
      const bDefault = defaultSelectionByProviderId.get(b.providerAccountId) ? 1 : 0;
      return aDefault - bDefault;
    });

    for (const pending of orderedRelinks) {
      addRowToGroup(
        pending.brokerageAuthorization ?? undefined,
        pending.institutionName ?? undefined,
        pending.platformId,
        { kind: "relink", key: relinkRowKey(pending.providerAccountId), pending },
      );
    }

    for (const acc of visibleAccounts) {
      addRowToGroup(connectionId(acc), institutionName(acc), acc.platformId, {
        kind: "account",
        key: acc.id,
        account: acc,
      });
    }

    return [...byKey.values()];
  }, [
    visiblePendingRelinks,
    visibleAccounts,
    connections,
    platforms,
    defaultSelectionByProviderId,
    t,
  ]);

  const { totalCount, readyCount, undecidedCount } = useMemo(() => {
    let ready = visibleAccounts.length;
    for (const pending of visiblePendingRelinks) {
      const sel =
        createdByProviderId[pending.providerAccountId] !== undefined
          ? NEW_ACCOUNT_VALUE
          : relinkDrafts[pending.providerAccountId]?.selection !== undefined
            ? (relinkDrafts[pending.providerAccountId]?.selection ?? "")
            : (defaultSelectionByProviderId.get(pending.providerAccountId) ?? "");
      if (!sel) continue;
      if (sel === NEW_ACCOUNT_VALUE || sel === SKIP_ACCOUNT_VALUE) {
        ready += 1;
        continue;
      }
      const options = eligibleByProviderId.get(pending.providerAccountId) ?? [];
      const target = options.find((opt) => opt.localAccountId === sel);
      if (
        target &&
        (!target.isCurrentlyConnected ||
          relinkDrafts[pending.providerAccountId]?.replaceExistingBinding === true)
      ) {
        ready += 1;
      }
    }
    const total = visibleAccounts.length + visiblePendingRelinks.length;
    return { totalCount: total, readyCount: ready, undecidedCount: total - ready };
  }, [
    visibleAccounts.length,
    visiblePendingRelinks,
    createdByProviderId,
    relinkDrafts,
    defaultSelectionByProviderId,
    eligibleByProviderId,
  ]);

  useEffect(() => {
    onSummaryChange?.({ totalCount, readyCount, undecidedCount });
  }, [totalCount, readyCount, undecidedCount, onSummaryChange]);

  const clearRowError = (rowKey: string) => {
    setRowErrors((prev) => {
      if (!(rowKey in prev)) return prev;
      const next = { ...prev };
      delete next[rowKey];
      return next;
    });
  };

  const updateSetup = (rowKey: string, field: keyof AccountSetup, value: string) => {
    clearRowError(rowKey);
    setEdits((prev) => ({
      ...prev,
      [rowKey]: { ...prev[rowKey], [field]: value },
    }));
  };

  const toggleExpanded = (rowKey: string) => {
    setExpandedIds((prev) => {
      const next = new Set(prev);
      if (next.has(rowKey)) next.delete(rowKey);
      else next.add(rowKey);
      return next;
    });
  };

  const handleRelinkSelectionChange = (pending: PendingBrokerRelink, nextSelection: string) => {
    const providerAccountId = pending.providerAccountId;
    const rowKey = relinkRowKey(providerAccountId);
    previewSeqRef.current[providerAccountId] = (previewSeqRef.current[providerAccountId] ?? 0) + 1;
    clearRowError(rowKey);
    setPreviews((prev) => {
      if (!(providerAccountId in prev)) return prev;
      const next = { ...prev };
      delete next[providerAccountId];
      return next;
    });
    setRelinkDrafts((prev) => ({
      ...prev,
      [providerAccountId]: {
        ...prev[providerAccountId],
        selection: nextSelection,
        replaceExistingBinding: false,
      },
    }));
    if (!nextSelection || nextSelection === SKIP_ACCOUNT_VALUE) {
      setExpandedIds((prev) => {
        if (!prev.has(rowKey)) return prev;
        const next = new Set(prev);
        next.delete(rowKey);
        return next;
      });
    }
  };

  const handlePreview = async (pending: PendingBrokerRelink, target: RelinkTargetOption) => {
    const providerAccountId = pending.providerAccountId;
    const draft = relinkDrafts[providerAccountId];
    const startDate =
      target.trackingMode !== "HOLDINGS" && draft?.startDate?.trim()
        ? draft.startDate.trim()
        : undefined;
    const seq = (previewSeqRef.current[providerAccountId] ?? 0) + 1;
    previewSeqRef.current[providerAccountId] = seq;

    setPreviewingIds((prev) => new Set(prev).add(providerAccountId));
    try {
      const nextPreview = await previewMutation.mutateAsync({
        providerAccountId,
        targetAccountId: target.localAccountId,
        startDate,
      });
      if (previewSeqRef.current[providerAccountId] !== seq) return;
      setPreviews((prev) => ({ ...prev, [providerAccountId]: nextPreview }));
    } catch (error) {
      if (previewSeqRef.current[providerAccountId] !== seq) return;
      toast.error(t("connect:relink.previewFailed"), {
        description: formatError(error, t),
      });
    } finally {
      setPreviewingIds((prev) => {
        const next = new Set(prev);
        next.delete(providerAccountId);
        return next;
      });
    }
  };

  const invalidateAfterSave = () => {
    void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_RELINK_CANDIDATES] });
    void queryClient.invalidateQueries({ queryKey: [QueryKeys.ACCOUNTS] });
    void queryClient.invalidateQueries({ queryKey: [QueryKeys.ACCOUNTS_SUMMARY] });
    void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_ACCOUNTS] });
    void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_CONNECTIONS] });
    void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_SYNC_STATES] });
    void queryClient.invalidateQueries({ queryKey: [QueryKeys.IMPORT_RUNS] });
    void queryClient.invalidateQueries({ queryKey: [QueryKeys.SYNCED_ACCOUNTS] });
    void queryClient.invalidateQueries({ queryKey: [QueryKeys.ACTIVITIES] });
    void queryClient.invalidateQueries({ queryKey: [QueryKeys.ACTIVITY_DATA] });
    invalidateSpendingCaches(queryClient);
    void queryClient.invalidateQueries({ queryKey: [QueryKeys.HOLDINGS] });
    void queryClient.invalidateQueries({ queryKey: [QueryKeys.PORTFOLIO_SUMMARY] });
    void queryClient.invalidateQueries({ queryKey: [QueryKeys.NET_WORTH] });
  };

  const handleSave = async () => {
    const readyRelinks = visiblePendingRelinks.filter(isRelinkRowReady);
    const readyAccounts = visibleAccounts;
    if (readyRelinks.length === 0 && readyAccounts.length === 0) return;

    // 2a. Validate all editable names first before making any backend mutation.
    const invalidRowKeys: string[] = [];
    for (const pending of readyRelinks) {
      const sel = selectionForRelink(pending);
      if (sel === NEW_ACCOUNT_VALUE) {
        const setup = setupForNewRelink(pending);
        if (nameErrorKey(pending.name, setup)) {
          invalidRowKeys.push(relinkRowKey(pending.providerAccountId));
        }
      }
    }
    for (const acc of readyAccounts) {
      if (nameErrorKey(acc.name, setupForAccount(acc))) {
        invalidRowKeys.push(acc.id);
      }
    }
    if (invalidRowKeys.length > 0) {
      setTriedSave(true);
      setExpandedIds((prev) => new Set([...prev, ...invalidRowKeys]));
      return;
    }

    setIsSaving(true);
    const nextRowErrors: Record<string, string> = {};
    const newlyCompleted = new Set<string>();
    const createdSettingsQueue: {
      pending: PendingBrokerRelink;
      rowKey: string;
      record: CreatedRelinkAccount;
      setup: AccountSetup;
      desiredSpending: boolean;
    }[] = [];

    const busyDeadline = Date.now() + BUSY_WAIT_MS;
    let linkedAnySyncStarted = false;
    let modeChangeStartedSync = false;

    try {
      // 2a. Resolve relinks one at a time. Links run with syncAfterResolve: true;
      // new accounts run with syncAfterResolve: false so settings go after all resolves.
      for (const pending of readyRelinks) {
        const providerAccountId = pending.providerAccountId;
        const rowKey = relinkRowKey(providerAccountId);
        const sel = selectionForRelink(pending);
        const existingCreated = createdByProviderIdRef.current[providerAccountId];

        if (existingCreated) {
          createdSettingsQueue.push({
            pending,
            rowKey,
            record: existingCreated,
            setup: setupForNewRelink(pending),
            desiredSpending: isNewRelinkInSpending(pending),
          });
          continue;
        }

        if (sel === SKIP_ACCOUNT_VALUE) {
          try {
            await resolveWhenFree(
              {
                providerAccountId,
                action: "skip",
              },
              busyDeadline,
            );
            newlyCompleted.add(rowKey);
          } catch (error) {
            nextRowErrors[rowKey] = formatError(error, t);
          }
          continue;
        }

        if (sel === NEW_ACCOUNT_VALUE) {
          try {
            const response = await resolveWhenFree(
              {
                providerAccountId,
                action: "create_new",
                syncAfterResolve: false,
              },
              busyDeadline,
            );
            if (!response.localAccountId) {
              throw new Error(t("connect:relink.resolveFailed"));
            }
            const brokerAcc = brokerAccountById.get(providerAccountId);
            const record: CreatedRelinkAccount = {
              id: response.localAccountId,
              isActive: brokerAcc?.status !== "closed",
              defaultTrackingMode: defaultTrackingModeForType(pending.accountType),
              defaultSpending: isCreditCardType(pending.accountType),
            };
            const setup = setupForNewRelink(pending);
            const desiredSpending = isNewRelinkInSpending(pending);

            // Persist the created local ID so retrying never creates a second account,
            // and mirror edits onto the new local ID in case ACCOUNTS refetches before retry.
            createdByProviderIdRef.current = {
              ...createdByProviderIdRef.current,
              [providerAccountId]: record,
            };
            setCreatedByProviderId(createdByProviderIdRef.current);
            setEdits((prev) => ({ ...prev, [record.id]: setup }));
            if (isSpendingAccountType(pending.accountType)) {
              setSpendingChoices((prev) => ({ ...prev, [record.id]: desiredSpending }));
            }

            createdSettingsQueue.push({
              pending,
              rowKey,
              record,
              setup,
              desiredSpending,
            });
          } catch (error) {
            nextRowErrors[rowKey] = formatError(error, t);
          }
          continue;
        }

        // Link to existing account
        const options = eligibleByProviderId.get(providerAccountId) ?? [];
        const target = options.find((opt) => opt.localAccountId === sel);
        if (!target) continue;
        const draft = relinkDrafts[providerAccountId];
        const startDate =
          target.trackingMode !== "HOLDINGS" && draft?.startDate?.trim()
            ? draft.startDate.trim()
            : undefined;

        try {
          const response = await resolveWhenFree(
            {
              providerAccountId,
              action: "link_existing",
              targetAccountId: target.localAccountId,
              reactivateIfArchived: target.isArchived,
              replaceExistingBinding: target.isCurrentlyConnected
                ? draft?.replaceExistingBinding === true
                : false,
              startDate,
              syncAfterResolve: true,
            },
            busyDeadline,
          );
          newlyCompleted.add(rowKey);
          if (response.reconciliation?.providerReady) {
            linkedAnySyncStarted = true;
          }
        } catch (error) {
          const message = formatError(error, t);
          nextRowErrors[rowKey] = message;
          // The link can be saved before its history fails to import. The refetch then drops
          // the row and its error, so say it outside the list too.
          toast.error(t("connect:relink.resolveFailed"), {
            description: `${pending.name}: ${message}`,
          });
        }
      }

      // 2b. Save Spending choices first so a failed Spending write leaves the pending_review
      // mark intact for retry, then save account settings (tracking mode, name, group, mark).
      const spendingFailedKeys = new Set<string>();
      const spendingChangedKeys: { rowKey: string; localAccountId: string }[] = [];

      if (isSpendingEnabled) {
        const reviewedAccountIds = new Set(readyAccounts.map((acc) => acc.id));
        const nextSpendingSet = new Set(
          spendingAccountIds.filter((id) => !reviewedAccountIds.has(id) || isAccountInSpending(id)),
        );

        for (const acc of readyAccounts) {
          if (!isSpendingAccountType(acc.accountType)) continue;
          const desired = isAccountInSpending(acc.id);
          const wasIncluded = spendingAccountIds.includes(acc.id);
          if (desired) nextSpendingSet.add(acc.id);
          else nextSpendingSet.delete(acc.id);
          if (desired !== wasIncluded) {
            spendingChangedKeys.push({ rowKey: acc.id, localAccountId: acc.id });
          }
        }

        for (const item of createdSettingsQueue) {
          if (!isSpendingAccountType(item.pending.accountType)) continue;
          if (item.desiredSpending) nextSpendingSet.add(item.record.id);
          else nextSpendingSet.delete(item.record.id);
          if (item.desiredSpending !== item.record.defaultSpending) {
            spendingChangedKeys.push({
              rowKey: item.rowKey,
              localAccountId: item.record.id,
            });
          }
        }

        if (spendingChangedKeys.length > 0) {
          try {
            await spendingMutation.mutateAsync({ accountIds: [...nextSpendingSet] });
          } catch (error) {
            const message = formatError(error, t);
            for (const entry of spendingChangedKeys) {
              spendingFailedKeys.add(entry.rowKey);
              spendingFailedKeys.add(entry.localAccountId);
              nextRowErrors[entry.rowKey] = message;
              nextRowErrors[entry.localAccountId] = message;
            }
          }
        }
      }

      // Save settings for newly created relink accounts.
      for (const item of createdSettingsQueue) {
        if (spendingFailedKeys.has(item.rowKey)) continue;
        const { pending, rowKey, record, setup } = item;
        const modeChanged = setup.trackingMode !== record.defaultTrackingMode;
        try {
          await updateAccount({
            id: record.id,
            name: resolveNameToSave(pending.name, setup),
            accountType: normalizeAccountType(pending.accountType),
            currency: pending.currency,
            ...(setup.group.trim() ? { group: setup.group.trim() } : {}),
            isDefault: false,
            isActive: record.isActive,
            isArchived: false,
            trackingMode: setup.trackingMode,
            clearPendingReview: true,
          });
          newlyCompleted.add(rowKey);
          newlyCompleted.add(record.id);
          modeChangeStartedSync ||= modeChanged && setup.trackingMode === "TRANSACTIONS";
        } catch (error) {
          const message = formatError(error, t);
          nextRowErrors[rowKey] = message;
          nextRowErrors[record.id] = message;
        }
      }

      // Save settings for already-created review accounts.
      for (const acc of readyAccounts) {
        if (spendingFailedKeys.has(acc.id)) continue;
        const setup = setupForAccount(acc);
        const modeChanged = setup.trackingMode !== acc.trackingMode;
        const detailsChanged =
          resolveNameToSave(acc.name, setup) !== acc.name || setup.group !== (acc.group ?? "");
        if (!modeChanged && !detailsChanged && !isPendingReview(acc)) {
          newlyCompleted.add(acc.id);
          continue;
        }

        try {
          await updateAccount({
            id: acc.id,
            name: resolveNameToSave(acc.name, setup),
            accountType: acc.accountType,
            currency: acc.currency,
            // Left out, the stored group stays; null clears it.
            ...(setup.group !== (acc.group ?? "") ? { group: setup.group || null } : {}),
            isDefault: acc.isDefault,
            isActive: acc.isActive,
            isArchived: acc.isArchived,
            trackingMode: setup.trackingMode,
            ...(isPendingReview(acc) ? { clearPendingReview: true } : {}),
          });
          newlyCompleted.add(acc.id);
          modeChangeStartedSync ||=
            modeChanged &&
            (acc.trackingMode === "NOT_SET" || setup.trackingMode === "TRANSACTIONS");
        } catch (error) {
          nextRowErrors[acc.id] = formatError(error, t);
        }
      }

      // 2c. Start one broker sync at the end if new accounts were created and saved,
      // and no tracking mode change already started one. A retry saves an account created
      // by an earlier attempt, which may have moved to the already-created rows since.
      const savedCreatedAccount = Object.values(createdByProviderIdRef.current).some((created) =>
        newlyCompleted.has(created.id),
      );
      let triggeredManualSync = false;
      if (savedCreatedAccount && !modeChangeStartedSync) {
        try {
          await syncBrokerData();
          triggeredManualSync = true;
        } catch (error) {
          toast.error(t("connect:sync.startFailed", { error: formatError(error, t) }));
        }
      }

      const nextCompleted = new Set([...completedKeys, ...newlyCompleted]);
      setCompletedKeys(nextCompleted);
      setRowErrors(nextRowErrors);

      const remainingRelinks = pendingRelinks.filter((p) => {
        const key = relinkRowKey(p.providerAccountId);
        if (nextCompleted.has(key)) return false;
        const created = createdByProviderIdRef.current[p.providerAccountId];
        if (created && nextCompleted.has(created.id)) return false;
        return true;
      });
      const remainingAccounts = accounts.filter((acc) => !nextCompleted.has(acc.id));

      if (remainingAccounts.length === 0) {
        toast.dismiss(NEW_ACCOUNTS_TOAST_ID);
      }
      if (remainingRelinks.length === 0) {
        toast.dismiss(PENDING_RELINKS_TOAST_ID);
      }

      invalidateAfterSave();

      const hasErrors = Object.keys(nextRowErrors).length > 0;
      const syncStarted = modeChangeStartedSync || triggeredManualSync || linkedAnySyncStarted;

      // 2e. Leave only when nothing failed and nothing is undecided.
      if (!hasErrors && undecidedCount === 0) {
        onDone();
        if (syncStarted) {
          toast.success(t("connect:newAccounts.configured"), {
            description: t("connect:newAccounts.configuredDescription"),
          });
        } else {
          toast.success(t("connect:newAccounts.reviewed"));
        }
      }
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
                      {t("connect:connections.accountCount", { count: group.rows.length })}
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
                  {group.rows.map((row) => {
                    if (row.kind === "account") {
                      const acc = row.account;
                      const setup = setupForAccount(acc);
                      const creditCard = isCreditCardType(acc.accountType);
                      const expanded = expandedIds.has(acc.id);
                      const nameError = triedSave ? nameErrorKey(acc.name, setup) : null;
                      const typeLabelKey = ACCOUNT_TYPE_LABEL_KEYS[acc.accountType];
                      const maskedNumber = maskAccountNumber(acc.accountNumber);
                      const impact = creditCard
                        ? t("connect:newAccounts.cardImpact")
                        : setup.trackingMode === "HOLDINGS"
                          ? t("connect:newAccounts.holdingsImpact")
                          : t("connect:newAccounts.transactionsImpact");
                      const switchingToTransactions =
                        acc.trackingMode === "HOLDINGS" && setup.trackingMode === "TRANSACTIONS";
                      const rowError = rowErrors[acc.id];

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
                                    checked={isAccountInSpending(acc.id)}
                                    onCheckedChange={(checked) => {
                                      clearRowError(acc.id);
                                      setSpendingChoices((prev) => ({
                                        ...prev,
                                        [acc.id]: checked,
                                      }));
                                    }}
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

                          {rowError && (
                            <Alert
                              role="alert"
                              variant="destructive"
                              className="mt-3 py-2 sm:ms-12 sm:w-auto"
                            >
                              <Icons.AlertCircle className="size-4" aria-hidden="true" />
                              <AlertDescription className="text-xs">{rowError}</AlertDescription>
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
                                  <p
                                    id={`name-error-${acc.id}`}
                                    className="text-destructive text-xs"
                                  >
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
                    }

                    // Pending relink row
                    const { pending, key: rowKey } = row;
                    const providerAccountId = pending.providerAccountId;
                    const eligibleOptions = eligibleByProviderId.get(providerAccountId) ?? [];
                    const selection = selectionForRelink(pending);
                    const draft = relinkDrafts[providerAccountId];
                    const isUndecided = !selection;
                    const isNewAccount = selection === NEW_ACCOUNT_VALUE;
                    const isSkip = selection === SKIP_ACCOUNT_VALUE;
                    const selectedTarget =
                      !isUndecided && !isNewAccount && !isSkip
                        ? (eligibleOptions.find((opt) => opt.localAccountId === selection) ?? null)
                        : null;
                    const isLinked = selectedTarget !== null;
                    const isAlreadyCreated = Boolean(createdByProviderId[providerAccountId]);

                    const setup = setupForNewRelink(pending);
                    const creditCard = isCreditCardType(pending.accountType);
                    const expanded = expandedIds.has(rowKey);
                    const canExpand = isLinked || isNewAccount;
                    const maskedNumber = maskAccountNumber(pending.accountNumber);
                    const typeLabelKey = ACCOUNT_TYPE_LABEL_KEYS[pending.accountType];
                    const typeLabel = typeLabelKey ? t(typeLabelKey) : pending.accountType;
                    const nameError =
                      isNewAccount && triedSave ? nameErrorKey(pending.name, setup) : null;
                    const rowError = rowErrors[rowKey];

                    const preview = previews[providerAccountId];
                    const matchingPreview =
                      preview &&
                      selectedTarget &&
                      preview.targetAccountId === selectedTarget.localAccountId
                        ? preview
                        : null;
                    const isPreviewing = previewingIds.has(providerAccountId);
                    const isHoldingsTarget = selectedTarget?.trackingMode === "HOLDINGS";
                    const switchingToTransactions =
                      isNewAccount && !creditCard && setup.trackingMode === "TRANSACTIONS";

                    let subtitle: string;
                    if (isUndecided) {
                      subtitle = `${typeLabel} · ${t("connect:relink.mayMatchExisting")}`;
                    } else if (isSkip) {
                      subtitle = `${typeLabel} · ${t("connect:relink.dontSyncSubtitle")}`;
                    } else if (isNewAccount) {
                      const impact = creditCard
                        ? t("connect:newAccounts.cardImpact")
                        : setup.trackingMode === "HOLDINGS"
                          ? t("connect:newAccounts.holdingsImpact")
                          : t("connect:newAccounts.transactionsImpact");
                      subtitle = `${typeLabel} · ${impact}`;
                    } else if (selectedTarget?.candidate) {
                      subtitle = `${typeLabel} · ${t(matchReasonKey(selectedTarget.candidate.reason))}`;
                    } else if (selectedTarget?.isArchived) {
                      subtitle = `${typeLabel} · ${t("connect:relink.archived")}`;
                    } else {
                      subtitle = typeLabel;
                    }

                    const selectOptions: ResponsiveSelectOption[] = [
                      ...eligibleOptions.map((option) => {
                        const owner = claimedTargetOwner.get(option.localAccountId);
                        const takenByOther = owner !== undefined && owner !== providerAccountId;
                        return {
                          value: option.localAccountId,
                          label: option.localAccountName,
                          description: maskAccountNumber(option.accountNumber) ?? undefined,
                          trailingLabel: option.isCurrentlyConnected
                            ? t("connect:relink.alreadySyncing")
                            : option.isArchived
                              ? t("connect:relink.archived")
                              : undefined,
                          disabled: takenByOther,
                        };
                      }),
                      {
                        value: NEW_ACCOUNT_VALUE,
                        label: t("connect:relink.newAccount"),
                        separatorBefore: eligibleOptions.length > 0,
                      },
                      ...(canManageConnections
                        ? [
                            {
                              value: SKIP_ACCOUNT_VALUE,
                              label: t("connect:relink.dontSync"),
                            },
                          ]
                        : []),
                    ];

                    const replaceCheckboxId = `relink-replace-${providerAccountId}`;
                    const startDateInputId = `relink-start-date-${providerAccountId}`;

                    return (
                      <li
                        key={rowKey}
                        className="px-4 py-3"
                        data-testid={`pending-relink-${providerAccountId}`}
                      >
                        <div className="grid grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-3 gap-y-2.5 sm:grid-cols-[auto_minmax(0,1fr)_auto_auto]">
                          <AccountTypeIconTile
                            accountType={pending.accountType}
                            className={cn(
                              "size-9 rounded-lg [&>svg]:size-4.5",
                              isSkip && "opacity-50",
                            )}
                          />
                          <div className="min-w-0">
                            <p className="flex items-baseline gap-2 text-sm font-medium">
                              <span
                                dir="auto"
                                className={cn(
                                  "truncate rtl:text-right",
                                  isSkip && "text-muted-foreground",
                                )}
                              >
                                {isNewAccount ? setup.name || pending.name : pending.name}
                              </span>
                              {maskedNumber && (
                                <span
                                  dir="ltr"
                                  className="text-muted-foreground shrink-0 text-xs font-normal tabular-nums"
                                >
                                  {maskedNumber}
                                </span>
                              )}
                              {pending.isPaper && (
                                <Badge variant="outline" className="text-2xs h-5 shrink-0">
                                  {t("connect:accounts.paper")}
                                </Badge>
                              )}
                            </p>
                            <p
                              className={cn(
                                "text-xs",
                                // The reason for asking stays readable on a phone.
                                isUndecided ? "text-warning" : "text-muted-foreground truncate",
                              )}
                            >
                              {subtitle}
                            </p>
                          </div>

                          <div className="order-3 col-span-2 col-start-2 sm:order-none sm:col-span-1 sm:col-start-auto sm:w-52">
                            <ResponsiveSelect
                              id={`relink-select-${providerAccountId}`}
                              aria-label={t("connect:relink.chooseAccountFor", {
                                name: pending.name,
                              })}
                              sheetTitle={t("connect:relink.whereShouldAccountGo", {
                                name: pending.name,
                              })}
                              value={selection}
                              onValueChange={(nextValue) =>
                                handleRelinkSelectionChange(pending, nextValue)
                              }
                              options={selectOptions}
                              placeholder={t("connect:relink.chooseAccount")}
                              disabled={isSaving || isAlreadyCreated}
                              triggerClassName={cn(
                                "w-full",
                                isUndecided &&
                                  "border-warning/70 text-foreground data-placeholder:text-foreground",
                              )}
                            />
                          </div>

                          {canExpand ? (
                            <Button
                              variant="ghost"
                              size="icon"
                              className="order-2 size-8 shrink-0 sm:order-none"
                              aria-expanded={expanded}
                              aria-label={
                                isNewAccount
                                  ? t("connect:newAccounts.editDetails", { name: pending.name })
                                  : t("connect:relink.moreOptions", { name: pending.name })
                              }
                              onClick={() => toggleExpanded(rowKey)}
                            >
                              <Icons.ChevronDown
                                className={cn(
                                  "size-4 transition-transform",
                                  expanded && "rotate-180",
                                )}
                              />
                            </Button>
                          ) : (
                            <span
                              className="order-2 hidden size-8 shrink-0 sm:order-none sm:block"
                              aria-hidden="true"
                            />
                          )}
                        </div>

                        {/* New account controls: Holdings/Transactions + Include in Spending */}
                        {isNewAccount &&
                          (!creditCard ||
                            (isSpendingEnabled && isSpendingAccountType(pending.accountType))) && (
                            <div className="mt-2.5 flex flex-wrap items-center gap-x-4 gap-y-2 ps-12">
                              {!creditCard && (
                                <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
                                  <RadioGroup
                                    value={setup.trackingMode}
                                    onValueChange={(value) =>
                                      updateSetup(rowKey, "trackingMode", value as TrackingMode)
                                    }
                                    disabled={isSaving}
                                    aria-label={`${t("connect:newAccounts.trackingMode")} — ${pending.name}`}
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
                                  <TrackingModeInfo />
                                </div>
                              )}
                              {isSpendingEnabled && isSpendingAccountType(pending.accountType) && (
                                <label className="text-muted-foreground flex cursor-pointer items-center gap-2 text-xs">
                                  {t("connect:newAccounts.trackInSpending")}
                                  <Switch
                                    size="sm"
                                    checked={isNewRelinkInSpending(pending)}
                                    onCheckedChange={(checked) => {
                                      clearRowError(rowKey);
                                      setSpendingChoices((prev) => ({
                                        ...prev,
                                        [rowKey]: checked,
                                      }));
                                    }}
                                  />
                                </label>
                              )}
                            </div>
                          )}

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

                        {/* Archived target hint */}
                        {isLinked && selectedTarget.isArchived && (
                          <p className="text-muted-foreground mt-2 flex items-center gap-1.5 text-xs sm:ms-12">
                            <Icons.Info className="size-3.5 shrink-0" aria-hidden="true" />
                            <span>{t("connect:relink.willUnarchiveHint")}</span>
                          </p>
                        )}

                        {/* Target already syncing elsewhere: always visible without opening arrow */}
                        {isLinked && selectedTarget.isCurrentlyConnected && (
                          <Alert variant="warning" className="mt-3 py-2.5 sm:ms-12 sm:w-auto">
                            <Icons.AlertTriangle className="size-4" aria-hidden="true" />
                            <AlertTitle className="text-xs font-semibold">
                              {t("connect:relink.replaceConnectionWarningTitle")}
                            </AlertTitle>
                            <AlertDescription className="mt-1 space-y-2 text-xs leading-relaxed">
                              <p>{t("connect:relink.replaceConnectionWarningDescription")}</p>
                              <label
                                htmlFor={replaceCheckboxId}
                                className="text-foreground flex min-h-8 cursor-pointer items-center gap-2 font-medium"
                              >
                                <Checkbox
                                  id={replaceCheckboxId}
                                  checked={draft?.replaceExistingBinding === true}
                                  disabled={isSaving}
                                  onCheckedChange={(checked) => {
                                    clearRowError(rowKey);
                                    setRelinkDrafts((prev) => ({
                                      ...prev,
                                      [providerAccountId]: {
                                        ...prev[providerAccountId],
                                        replaceExistingBinding: checked === true,
                                      },
                                    }));
                                  }}
                                />
                                <span>{t("connect:relink.replaceConnectionConfirm")}</span>
                              </label>
                            </AlertDescription>
                          </Alert>
                        )}

                        {/* Per-row save failure */}
                        {rowError && (
                          <Alert
                            role="alert"
                            variant="destructive"
                            className="mt-3 py-2 sm:ms-12 sm:w-auto"
                          >
                            <Icons.AlertCircle className="size-4" aria-hidden="true" />
                            <AlertDescription className="text-xs">{rowError}</AlertDescription>
                          </Alert>
                        )}

                        {/* Expanded section for linked rows: preview + optional start date */}
                        {expanded && isLinked && selectedTarget && (
                          <div className="space-y-3 pt-3 pb-1 sm:ms-12">
                            {!isHoldingsTarget && (
                              <div className="space-y-1.5 sm:max-w-xs">
                                <Label htmlFor={startDateInputId} className="text-xs">
                                  {t("connect:relink.startDateLabel")}
                                </Label>
                                <Input
                                  id={startDateInputId}
                                  type="date"
                                  dir="ltr"
                                  className="min-h-10 sm:min-h-9"
                                  value={draft?.startDate ?? ""}
                                  disabled={isSaving}
                                  onChange={(e) => {
                                    previewSeqRef.current[providerAccountId] =
                                      (previewSeqRef.current[providerAccountId] ?? 0) + 1;
                                    clearRowError(rowKey);
                                    setPreviews((prev) => {
                                      if (!(providerAccountId in prev)) return prev;
                                      const next = { ...prev };
                                      delete next[providerAccountId];
                                      return next;
                                    });
                                    setRelinkDrafts((prev) => ({
                                      ...prev,
                                      [providerAccountId]: {
                                        ...prev[providerAccountId],
                                        startDate: e.target.value,
                                      },
                                    }));
                                  }}
                                />
                                <p className="text-muted-foreground text-xs leading-relaxed">
                                  {t("connect:relink.startDateHelp")}
                                </p>
                              </div>
                            )}

                            <div>
                              <Button
                                type="button"
                                variant="outline"
                                size="sm"
                                disabled={isPreviewing || isSaving}
                                onClick={() => void handlePreview(pending, selectedTarget)}
                              >
                                {isPreviewing ? (
                                  <>
                                    <Spinner className="me-1.5 size-3.5" />
                                    {t("connect:relink.previewing")}
                                  </>
                                ) : (
                                  <>
                                    <Icons.Eye className="me-1.5 size-3.5" />
                                    {t("connect:relink.previewButton")}
                                  </>
                                )}
                              </Button>
                            </div>

                            {matchingPreview && <RelinkPreviewPanel preview={matchingPreview} />}
                          </div>
                        )}

                        {/* Expanded section for new account rows: name + group */}
                        {expanded && isNewAccount && (
                          <div className="grid gap-4 pt-3 pb-1 sm:ms-12 sm:grid-cols-2">
                            <div className="space-y-2">
                              <Label htmlFor={`name-${rowKey}`}>
                                {t("connect:newAccounts.accountName")}
                              </Label>
                              <Input
                                id={`name-${rowKey}`}
                                value={setup.name}
                                onChange={(e) => updateSetup(rowKey, "name", e.target.value)}
                                aria-invalid={nameError ? true : undefined}
                                aria-describedby={nameError ? `name-error-${rowKey}` : undefined}
                              />
                              {nameError && (
                                <p id={`name-error-${rowKey}`} className="text-destructive text-xs">
                                  {t(nameError)}
                                </p>
                              )}
                            </div>
                            <div className="space-y-2">
                              <Label htmlFor={`group-${rowKey}`}>
                                {t("connect:newAccounts.group")}
                              </Label>
                              <Input
                                id={`group-${rowKey}`}
                                value={setup.group}
                                placeholder={t("connect:newAccounts.groupPlaceholder")}
                                onChange={(e) => updateSetup(rowKey, "group", e.target.value)}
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
        <Button onClick={() => void handleSave()} disabled={isSaving || readyCount === 0}>
          {isSaving ? (
            <>
              <Spinner className="me-2 h-4 w-4" />
              {t("connect:newAccounts.saving")}
            </>
          ) : readyCount > 0 ? (
            t("connect:newAccounts.saveAccounts", { count: readyCount })
          ) : (
            t("connect:newAccounts.save")
          )}
        </Button>
      </div>
    </div>
  );
}
