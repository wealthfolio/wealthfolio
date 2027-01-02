import { ActivityStatus } from "@/lib/constants";
import type { Account } from "@/lib/types";
import type {
  BrokerRelinkCandidate,
  BrokerRelinkMatchConfidence,
  PendingBrokerRelink,
} from "../types";

export const RELINK_CANDIDATE_ACTIVITY_ID_META_KEY = "relink_candidate_activity_id";
export const RELINK_MATCH_REASON_META_KEY = "relink_match_reason";

export interface RelinkDuplicateInfo {
  candidateActivityId: string;
  reason: string | null;
}

function parseAccountMeta(meta: string | null | undefined): Record<string, unknown> | null {
  if (!meta) return null;
  try {
    const parsed: unknown = JSON.parse(meta);
    return parsed && typeof parsed === "object" && !Array.isArray(parsed)
      ? (parsed as Record<string, unknown>)
      : null;
  } catch {
    return null;
  }
}

/**
 * Mirrors `Account::ownership_kind() == LegacyPartner` in `crates/core` so the
 * relink picker never offers legacy partner accounts that the backend rejects.
 */
export function isLegacyPartnerAccount(account: Pick<Account, "meta">): boolean {
  const parsed = parseAccountMeta(account.meta);
  if (!parsed) return false;
  const ownershipKind = parsed.ownership_kind;
  if (typeof ownershipKind === "string") {
    return ownershipKind.trim().toUpperCase() === "LEGACY_PARTNER";
  }
  const owner = parsed.owner;
  if (owner && typeof owner === "object" && !Array.isArray(owner)) {
    return (owner as Record<string, unknown>).is_own_account === false;
  }
  return false;
}

export interface RelinkTargetOption {
  localAccountId: string;
  localAccountName: string;
  accountType: string;
  currency: string;
  trackingMode: Account["trackingMode"];
  accountNumber: string | null;
  isArchived: boolean;
  isCurrentlyConnected: boolean;
  isRecommended: boolean;
  candidate: BrokerRelinkCandidate | null;
}

const CONFIDENCE_RANK: Record<BrokerRelinkMatchConfidence, number> = {
  high: 0,
  medium: 1,
  low: 2,
};

/**
 * Builds the ordered list of local accounts a pending broker account can be linked to:
 * suggested matches first (recommended first, then confidence), followed by any other
 * same-currency, non-LegacyPartner local accounts (including manual/CSV and archived ones).
 */
export function eligibleLocalAccountsForRelink(
  pending: PendingBrokerRelink,
  localAccounts: Account[],
  activeProviderAccountIds?: Set<string>,
): RelinkTargetOption[] {
  const candidateById = new Map(pending.candidates.map((c) => [c.localAccountId, c]));
  const localById = new Map(localAccounts.map((a) => [a.id, a]));
  const targetCurrency = pending.currency.trim().toUpperCase();
  const options: RelinkTargetOption[] = [];
  const seen = new Set<string>();

  for (const candidate of pending.candidates) {
    seen.add(candidate.localAccountId);
    const local = localById.get(candidate.localAccountId);
    options.push({
      localAccountId: candidate.localAccountId,
      localAccountName: local?.name ?? candidate.localAccountName,
      accountType: local?.accountType ?? candidate.accountType,
      currency: local?.currency ?? candidate.currency,
      trackingMode: local?.trackingMode ?? candidate.trackingMode,
      accountNumber: local?.accountNumber ?? candidate.accountNumber,
      isArchived: local?.isArchived ?? candidate.isArchived,
      isCurrentlyConnected: candidate.isCurrentlyConnected,
      isRecommended: pending.recommendedAccountId === candidate.localAccountId,
      candidate,
    });
  }

  for (const account of localAccounts) {
    if (seen.has(account.id)) continue;
    if (isLegacyPartnerAccount(account)) continue;
    if (account.currency.trim().toUpperCase() !== targetCurrency) continue;

    const boundProviderId = account.providerAccountId?.trim() || null;
    const isCurrentlyConnected = Boolean(
      boundProviderId &&
      boundProviderId !== pending.providerAccountId &&
      activeProviderAccountIds?.has(boundProviderId),
    );
    options.push({
      localAccountId: account.id,
      localAccountName: account.name,
      accountType: account.accountType,
      currency: account.currency,
      trackingMode: account.trackingMode,
      accountNumber: account.accountNumber ?? null,
      isArchived: account.isArchived,
      isCurrentlyConnected,
      isRecommended: pending.recommendedAccountId === account.id,
      candidate: candidateById.get(account.id) ?? null,
    });
  }

  return options.sort((a, b) => {
    if (a.isRecommended !== b.isRecommended) return a.isRecommended ? -1 : 1;
    if (a.candidate && !b.candidate) return -1;
    if (!a.candidate && b.candidate) return 1;
    if (a.candidate && b.candidate) {
      const rankDiff =
        CONFIDENCE_RANK[a.candidate.confidence] - CONFIDENCE_RANK[b.candidate.confidence];
      if (rankDiff !== 0) return rankDiff;
    }
    if (a.isArchived !== b.isArchived) return a.isArchived ? 1 : -1;
    return a.localAccountName.localeCompare(b.localAccountName);
  });
}

function parseActivityMetadata(
  metadata: Record<string, unknown> | string | null | undefined,
): Record<string, unknown> | null {
  if (!metadata) return null;
  if (typeof metadata === "string") {
    return parseAccountMeta(metadata);
  }
  return typeof metadata === "object" && !Array.isArray(metadata) ? metadata : null;
}

export interface RelinkDuplicateCandidateInput {
  status?: string | null;
  needsReview?: boolean | null;
  metadata?: Record<string, unknown> | string | null;
}

/**
 * Extracts relink duplicate metadata from a staged `DRAFT` activity that requires
 * explicit Keep Both / Discard Duplicate resolution.
 */
export function getRelinkDuplicateInfo(
  activity: RelinkDuplicateCandidateInput | null | undefined,
): RelinkDuplicateInfo | null {
  if (!activity) return null;
  if (activity.status !== ActivityStatus.DRAFT || !activity.needsReview) return null;
  const parsed = parseActivityMetadata(activity.metadata);
  const candidateId = parsed?.[RELINK_CANDIDATE_ACTIVITY_ID_META_KEY];
  if (typeof candidateId !== "string" || !candidateId.trim()) return null;
  const reason = parsed?.[RELINK_MATCH_REASON_META_KEY];
  return {
    candidateActivityId: candidateId.trim(),
    reason: typeof reason === "string" && reason.trim() ? reason.trim() : null,
  };
}

export function isRelinkDuplicateActivity(
  activity: RelinkDuplicateCandidateInput | null | undefined,
): boolean {
  return getRelinkDuplicateInfo(activity) !== null;
}
