import { useMemo } from "react";
import { useAccounts } from "@/hooks/use-accounts";
import { useAlternativeHoldings, useNetWorth } from "@/hooks/use-alternative-assets";
import { isLiabilityAccountType } from "@/lib/constants";
import {
  BORROWING_KEY_PREFIX,
  CREDIT_CARD_KEY_PREFIX,
  liabilityDetailPath,
} from "@/pages/net-worth/components/utils";

export type LiabilityKind = "creditCard" | "loan" | "borrowing";

/** Liability asset subtypes with their own label (`asset:altContent.liabilityType.*`). */
const LIABILITY_SUBTYPES = new Set([
  "mortgage",
  "auto_loan",
  "student_loan",
  "credit_card",
  "personal_loan",
  "heloc",
]);

/**
 * Label key for a liability's tag: its asset subtype (Mortgage, HELOC, ...) when it has one,
 * otherwise its kind (Credit card, Loan, Margin / credit line).
 */
export function liabilityLabelKey(item: LiabilityItem, kindKeys: Record<LiabilityKind, string>) {
  return item.liabilityType
    ? `asset:altContent.liabilityType.${item.liabilityType}`
    : kindKeys[item.kind];
}

export interface LiabilityItem {
  /**
   * Net worth breakdown key: `CREDIT_CARD:<accountId>` for cards, the asset id for loans,
   * `BORROWING:<accountId>` for an account whose cash is below zero (margin, credit line).
   */
  key: string;
  name: string;
  kind: LiabilityKind;
  /**
   * Amount owed in the base currency, as a positive magnitude. Zero when paid off, and also
   * zero when `unavailable`: then the balance is not known, not paid off.
   */
  owed: number;
  /** True when the balance could not be valued (for example a missing exchange rate). */
  unavailable?: boolean;
  /** Page that lists the liability's transactions or valuations. */
  path: string;
  /** Subtype of a liability asset, such as `mortgage` or `heloc`, when it has a label. */
  liabilityType?: string;
}

/**
 * Every liability with what is owed on it: active credit-card accounts (paid-off cards
 * included, so their transactions stay one click away), liability assets such as loans, and
 * money borrowed in other accounts: an investment or cash account whose cash is below zero,
 * such as a margin account or a portfolio line of credit. All amounts come from the net
 * worth balance sheet, so they match the Net Worth page.
 *
 * With `asOf` (YYYY-MM-DD, a past day) the amounts are those owed at the end of that day,
 * and only what was owed then is listed: a card paid off or not yet opened on that day is
 * left out.
 *
 * Hidden cards count like they do in net worth: listed while they carry a balance. A card
 * missing from an incomplete balance sheet is marked `unavailable` rather than paid off, and
 * `isError` reports a failed balance request, so callers never show it as nothing owed.
 */
export function useLiabilities(options: { asOf?: string } = {}) {
  const { asOf } = options;
  const {
    accounts,
    isLoading: isLoadingAccounts,
    isError: isAccountsError,
  } = useAccounts({ filterActive: false });
  const {
    data: netWorth,
    isLoading: isLoadingNetWorth,
    isError: isNetWorthError,
  } = useNetWorth(asOf ? { date: asOf } : undefined);

  const { data: holdings } = useAlternativeHoldings();

  const items = useMemo((): LiabilityItem[] => {
    const subtypeById = new Map<string, string>();
    for (const holding of holdings ?? []) {
      const subtype = holding.metadata?.sub_type ?? holding.metadata?.liability_type;
      if (typeof subtype === "string" && LIABILITY_SUBTYPES.has(subtype)) {
        subtypeById.set(holding.id, subtype);
      }
    }

    const breakdown = netWorth?.liabilities?.breakdown ?? [];
    const owedByKey = new Map(
      breakdown
        .filter((item) => item.assetId)
        .map((item) => [item.assetId!, Number(item.value)] as const),
    );

    const isComplete = !netWorth?.valueStatus || netWorth.valueStatus === "complete";
    const cards: LiabilityItem[] = accounts
      .filter((account) => isLiabilityAccountType(account.accountType))
      // Hidden cards are listed while they carry a balance, and while an incomplete
      // balance sheet cannot rule one out.
      .filter(
        (account) =>
          account.isActive ||
          !isComplete ||
          owedByKey.has(`${CREDIT_CARD_KEY_PREFIX}${account.id}`),
      )
      .map((account) => {
        const key = `${CREDIT_CARD_KEY_PREFIX}${account.id}`;
        const owed = owedByKey.get(key);
        return {
          key,
          name: account.name,
          kind: "creditCard",
          owed: owed ?? 0,
          path: liabilityDetailPath(key),
          ...(owed === undefined && !isComplete ? { unavailable: true } : {}),
        };
      });

    const others: LiabilityItem[] = breakdown
      .filter((item) => item.assetId && !item.assetId.startsWith(CREDIT_CARD_KEY_PREFIX))
      .map((item) => ({
        key: item.assetId!,
        name: item.name,
        kind: item.assetId!.startsWith(BORROWING_KEY_PREFIX) ? "borrowing" : "loan",
        owed: Number(item.value),
        path: liabilityDetailPath(item.assetId!),
        liabilityType: subtypeById.get(item.assetId!),
      }));

    return [...cards, ...others]
      .filter((item) => !asOf || item.owed > 0 || item.unavailable)
      .sort((a, b) => b.owed - a.owed || a.name.localeCompare(b.name));
  }, [accounts, netWorth, holdings, asOf]);

  const totalOwed = useMemo(() => items.reduce((sum, item) => sum + item.owed, 0), [items]);

  return {
    items,
    totalOwed,
    currency: netWorth?.currency,
    isLoading: isLoadingAccounts || isLoadingNetWorth,
    /** The balances could not be read: show them as unavailable, not as nothing owed. */
    isError: isAccountsError || isNetWorthError,
    /**
     * Some balance could not be valued (a missing exchange rate, say): `totalOwed` and an
     * empty list are then not the whole picture.
     */
    isIncomplete: Boolean(netWorth?.valueStatus && netWorth.valueStatus !== "complete"),
  };
}
