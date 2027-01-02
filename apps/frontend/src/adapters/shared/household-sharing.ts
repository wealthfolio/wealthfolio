// Household Balance Sharing Commands (shared across Tauri and Web runtimes)

import { invoke, logger } from "./platform";

export type SharedAccountOwnership = "owner" | "joint";
export type SharedAccountValuationStatus = "complete" | "partial" | "unavailable";
export type HouseholdGrantDirection = "outgoing" | "incoming";

export interface SharedAccountSelectionInput {
  localAccountId: string;
  label: string;
  ownership: SharedAccountOwnership;
}

export interface PublisherAccountConfig {
  localAccountId: string;
  sharedAccountId: string;
  label: string;
  ownership: SharedAccountOwnership;
}

export interface HouseholdMemberStatus {
  id: string;
  fullName: string | null;
  email: string | null;
  avatarUrl: string | null;
  teamRole: string | null;
  isCurrentUser: boolean;
  hasTrustedDevice: boolean;
}

export interface EligibleShareAccountDto {
  id: string;
  name: string;
  accountType: string;
  currency: string;
  group: string | null;
  isBrokerConnected: boolean;
  suggestedFromLegacy: boolean;
  currentNetValue: string | null;
  valuationStatus: SharedAccountValuationStatus;
  valuedAt: string;
  sourceAsOf: string | null;
}

export interface HouseholdConvertedAccountView {
  grantId: string;
  direction: HouseholdGrantDirection;
  ownerUserId: string;
  ownerName: string | null;
  sharedAccountId: string;
  label: string;
  accountType: string;
  ownership: SharedAccountOwnership;
  currency: string;
  nativeNetValue: string | null;
  convertedNetValue: string | null;
  displayCurrency: string;
  fxUnavailable: boolean;
  valuationStatus: SharedAccountValuationStatus;
  valuedAt: string;
  sourceAsOf: string | null;
  isStale: boolean;
}

export interface HouseholdGrantView {
  grantId: string;
  direction: HouseholdGrantDirection;
  state: string;
  peerUserId: string;
  peerName: string | null;
  peerEmail: string | null;
  isCurrentDeviceBound: boolean;
  currentRevision: number;
  hasSnapshot: boolean;
  lastPublishedAt: string | null;
  isStale: boolean;
  awaitingFirstPublish: boolean;
  missingKey: boolean;
  decryptionError: string | null;
  configuredAccounts: PublisherAccountConfig[];
  accounts: HouseholdConvertedAccountView[];
  pairingSessionId: string | null;
  pairingStatus: string | null;
  pairingExpiresAt: string | null;
}

export interface HouseholdSharedNetWorthView {
  enabled: boolean;
  eligiblePlan: boolean;
  householdId: string;
  currentUserId: string;
  currentDeviceId: string | null;
  isDeviceTrusted: boolean;
  displayCurrency: string;
  totalSharedNetWorth: string | null;
  ownSharedSubtotal: string | null;
  partnerSharedSubtotal: string | null;
  jointSharedSubtotal: string | null;
  hasPartialValues: boolean;
  hasMissingFx: boolean;
  members: HouseholdMemberStatus[];
  outgoingGrants: HouseholdGrantView[];
  incomingGrants: HouseholdGrantView[];
  eligibleAccounts: EligibleShareAccountDto[];
}

export interface HouseholdPairingStartResult {
  grantId: string;
  sessionId: string;
  inviteToken: string;
  expiresAt: string;
  recipientName: string | null;
  recipientEmail: string | null;
}

export interface HouseholdPairingClaimResult {
  grantId: string;
  sessionId: string;
  ownerUserId: string;
  ownerName: string | null;
  ownerEmail: string | null;
  status: string;
  expiresAt: string;
}

export interface HouseholdPairingPollResult {
  grantId: string;
  sessionId: string;
  status: string;
  grantState: string;
  activated: boolean;
  peerName: string | null;
  peerEmail: string | null;
  peerDeviceName: string | null;
  peerDevicePlatform: string | null;
  expiresAt: string;
}

export interface PublishHouseholdBalancesResult {
  grantId: string;
  revision: number;
  publishedAt: string;
  accountCount: number;
}

export const getHouseholdSharedNetWorth = async (): Promise<HouseholdSharedNetWorthView> => {
  try {
    return await invoke<HouseholdSharedNetWorthView>("get_household_shared_net_worth");
  } catch (error) {
    logger.error("Error loading household shared net worth.");
    throw error;
  }
};

export const startHouseholdPartnerPairing = async (
  recipientUserId: string,
  accounts: SharedAccountSelectionInput[],
): Promise<HouseholdPairingStartResult> => {
  try {
    return await invoke<HouseholdPairingStartResult>("start_household_partner_pairing", {
      recipientUserId,
      accounts,
    });
  } catch (error) {
    logger.error("Error starting household partner pairing.");
    throw error;
  }
};

export const claimHouseholdPartnerPairing = async (
  inviteToken: string,
): Promise<HouseholdPairingClaimResult> => {
  try {
    return await invoke<HouseholdPairingClaimResult>("claim_household_partner_pairing", {
      inviteToken,
    });
  } catch (error) {
    logger.error("Error claiming household partner pairing.");
    throw error;
  }
};

export const pollHouseholdPartnerPairing = async (
  sessionId: string,
): Promise<HouseholdPairingPollResult> => {
  try {
    return await invoke<HouseholdPairingPollResult>("poll_household_partner_pairing", {
      sessionId,
    });
  } catch (error) {
    logger.error("Error polling household partner pairing.");
    throw error;
  }
};

export const updateHouseholdSharedAccounts = async (
  grantId: string,
  accounts: SharedAccountSelectionInput[],
): Promise<PublishHouseholdBalancesResult> => {
  try {
    return await invoke<PublishHouseholdBalancesResult>("update_household_shared_accounts", {
      grantId,
      accounts,
    });
  } catch (error) {
    logger.error("Error updating household shared accounts.");
    throw error;
  }
};

export const publishHouseholdSharedBalances = async (): Promise<
  PublishHouseholdBalancesResult[]
> => {
  try {
    return await invoke<PublishHouseholdBalancesResult[]>("publish_household_shared_balances");
  } catch (error) {
    logger.error("Error publishing household shared balances.");
    throw error;
  }
};

export const revokeHouseholdShareGrant = async (
  grantId: string,
  reason?: string,
): Promise<void> => {
  try {
    await invoke<void>("revoke_household_share_grant", { grantId, reason });
  } catch (error) {
    logger.error("Error revoking household share grant.");
    throw error;
  }
};
