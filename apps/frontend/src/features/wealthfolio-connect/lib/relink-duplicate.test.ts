import { AccountType, ActivityStatus } from "@/lib/constants";
import type { Account } from "@/lib/types";
import { describe, expect, it } from "vitest";
import type { PendingBrokerRelink } from "../types";
import {
  eligibleLocalAccountsForRelink,
  getRelinkDuplicateInfo,
  isLegacyPartnerAccount,
  isRelinkDuplicateActivity,
} from "./relink-duplicate";

const makeAccount = (overrides: Partial<Account>): Account =>
  ({
    id: "acc-1",
    name: "TFSA",
    accountType: AccountType.SECURITIES,
    currency: "CAD",
    isDefault: false,
    isActive: true,
    isArchived: false,
    trackingMode: "TRANSACTIONS",
    createdAt: new Date("2025-01-01T00:00:00Z"),
    updatedAt: new Date("2025-01-01T00:00:00Z"),
    ...overrides,
  }) as Account;

const makePending = (overrides: Partial<PendingBrokerRelink> = {}): PendingBrokerRelink => ({
  providerAccountId: "prov-new",
  institutionAccountId: "inst-123",
  brokerageAuthorization: "auth-1",
  name: "Questrade TFSA",
  accountType: AccountType.SECURITIES,
  rawType: "TFSA",
  currency: "CAD",
  institutionName: "Questrade",
  platformId: "plat-1",
  accountNumber: "12345678",
  isPaper: false,
  candidates: [],
  recommendedAccountId: null,
  ...overrides,
});

describe("isLegacyPartnerAccount", () => {
  it("recognizes explicit ownership_kind and legacy owner flag", () => {
    expect(
      isLegacyPartnerAccount({ meta: JSON.stringify({ ownership_kind: "LEGACY_PARTNER" }) }),
    ).toBe(true);
    expect(
      isLegacyPartnerAccount({ meta: JSON.stringify({ owner: { is_own_account: false } }) }),
    ).toBe(true);
    expect(isLegacyPartnerAccount({ meta: JSON.stringify({ ownership_kind: "PERSONAL" }) })).toBe(
      false,
    );
    expect(
      isLegacyPartnerAccount({ meta: JSON.stringify({ owner: { is_own_account: true } }) }),
    ).toBe(false);
    expect(isLegacyPartnerAccount({ meta: "not-json" })).toBe(false);
    expect(isLegacyPartnerAccount({ meta: undefined })).toBe(false);
  });
});

describe("eligibleLocalAccountsForRelink", () => {
  it("orders recommended and suggested candidates first, includes manual/archived same-currency, and excludes legacy partner and cross-currency", () => {
    const pending = makePending({
      recommendedAccountId: "acc-rec",
      candidates: [
        {
          localAccountId: "acc-low",
          localAccountName: "Old TFSA",
          accountType: AccountType.SECURITIES,
          currency: "CAD",
          trackingMode: "TRANSACTIONS",
          platformId: "plat-1",
          accountNumber: null,
          isArchived: false,
          isCurrentlyConnected: false,
          previousProviderAccountId: "prov-old-1",
          confidence: "low",
          reason: "disconnected_institution_and_type",
        },
        {
          localAccountId: "acc-rec",
          localAccountName: "My TFSA",
          accountType: AccountType.SECURITIES,
          currency: "CAD",
          trackingMode: "TRANSACTIONS",
          platformId: "plat-1",
          accountNumber: "12345678",
          isArchived: true,
          isCurrentlyConnected: false,
          previousProviderAccountId: "prov-old-2",
          confidence: "high",
          reason: "institution_account_id",
        },
      ],
    });

    const localAccounts = [
      makeAccount({ id: "acc-low", name: "Old TFSA" }),
      makeAccount({ id: "acc-rec", name: "My TFSA", isArchived: true }),
      makeAccount({ id: "acc-manual", name: "Manual CSV TFSA" }),
      makeAccount({
        id: "acc-live",
        name: "Live Connected CAD",
        providerAccountId: "prov-live-other",
      }),
      makeAccount({ id: "acc-archived-manual", name: "Archived Manual", isArchived: true }),
      makeAccount({ id: "acc-usd", name: "USD Margin", currency: "USD" }),
      makeAccount({
        id: "acc-partner",
        name: "Partner TFSA",
        meta: JSON.stringify({ ownership_kind: "LEGACY_PARTNER" }),
      }),
    ];

    const options = eligibleLocalAccountsForRelink(
      pending,
      localAccounts,
      new Set(["prov-live-other"]),
    );

    expect(options.map((o) => o.localAccountId)).toEqual([
      "acc-rec",
      "acc-low",
      "acc-live",
      "acc-manual",
      "acc-archived-manual",
    ]);
    expect(options[0]).toMatchObject({ isRecommended: true, isArchived: true });
    expect(options.find((o) => o.localAccountId === "acc-live")?.isCurrentlyConnected).toBe(true);
    expect(options.find((o) => o.localAccountId === "acc-manual")?.isCurrentlyConnected).toBe(
      false,
    );
  });
});

describe("getRelinkDuplicateInfo", () => {
  it("extracts candidate ID and reason only for staged DRAFT needsReview activities", () => {
    expect(
      getRelinkDuplicateInfo({
        status: ActivityStatus.DRAFT,
        needsReview: true,
        metadata: {
          relink_candidate_activity_id: "act-existing",
          relink_match_reason: "shifted_date_or_fee",
        },
      }),
    ).toEqual({
      candidateActivityId: "act-existing",
      reason: "shifted_date_or_fee",
    });

    expect(
      getRelinkDuplicateInfo({
        status: ActivityStatus.DRAFT,
        needsReview: true,
        metadata: JSON.stringify({
          relink_candidate_activity_id: "act-json",
          relink_match_reason: "external_reference_changed_details",
        }),
      }),
    ).toEqual({
      candidateActivityId: "act-json",
      reason: "external_reference_changed_details",
    });

    expect(
      isRelinkDuplicateActivity({
        status: ActivityStatus.POSTED,
        needsReview: true,
        metadata: { relink_candidate_activity_id: "act-existing" },
      }),
    ).toBe(false);

    expect(
      isRelinkDuplicateActivity({
        status: ActivityStatus.DRAFT,
        needsReview: false,
        metadata: { relink_candidate_activity_id: "act-existing" },
      }),
    ).toBe(false);

    expect(
      isRelinkDuplicateActivity({
        status: ActivityStatus.DRAFT,
        needsReview: true,
        metadata: { relink_candidate_activity_id: "   " },
      }),
    ).toBe(false);
  });
});
