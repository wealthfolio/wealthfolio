import type { Activity } from "@/lib/types";
import type { PayeeLinkState, PayeeSummary } from "./payee";

export interface CashActivityFilter {
  accountIds?: string[];
  startDate?: string;
  endDate?: string;
  activityTypes?: string[];
}

export interface ActivityTaxonomyAssignment {
  id: string;
  activityId: string;
  taxonomyId: string;
  categoryId: string;
  weight: number;
  source: string;
  createdAt: string;
  updatedAt: string;
}

export interface ActivitySplit {
  id: string;
  activityId: string;
  taxonomyId: string;
  categoryId: string;
  amount: string | number;
  note?: string | null;
  sortOrder: number;
  createdAt: string;
  updatedAt: string;
}

export interface NewActivitySplit {
  taxonomyId: string;
  categoryId: string;
  amount: string | number;
  note?: string | null;
  sortOrder?: number | null;
}

export type CashFlowBucket = "spending" | "income" | "saving" | "neutral";
export type TransferLinkStatus = "linked" | "unlinked" | "invalid";

export type CashActivityStatusFilter =
  | "all"
  | "needs_review"
  | "uncategorized"
  | "categorized"
  /** Spending and income whose payee was not found yet. */
  | "no_payee"
  /**
   * To review, uncategorized, or, once there are payees, spending without one
   * while another such row has the same text.
   */
  | "to_review";

export type CashActivitySortField = "date" | "amount";
export type CashActivitySortDirection = "asc" | "desc";

/** Search request — mirrors `wealthfolio_spending::cash_activities::CashActivitySearchRequest`. */
export interface CashActivitySearchRequest {
  search?: string;
  activityIds?: string[];
  accountIds?: string[];
  activityTypes?: string[];
  categoryIds?: string[];
  subcategoryIds?: string[];
  eventIds?: string[];
  /** `NO_PAYEE_FILTER` is the transactions without a payee. */
  payeeIds?: string[];
  cashFlowBuckets?: CashFlowBucket[];
  status?: CashActivityStatusFilter;
  startDate?: string;
  endDate?: string;
  minAmount?: number;
  maxAmount?: number;
  sortBy?: CashActivitySortField;
  sortDir?: CashActivitySortDirection;
  offset?: number;
  limit?: number;
  /** Ask for the cash balance after each row (filled for exactly one account). */
  includeCashBalances?: boolean;
}

/**
 * Canonical cash-activity row. Mirrors
 * `wealthfolio_spending::cash_activities::CashActivity` — the portfolio-wide
 * `Activity` flattened with spending-domain enrichments (single-select
 * assignment + optional event tag). Both `list()` and `search()` return this
 * shape; consumers should always use it instead of bare `Activity` when in
 * the spending feature.
 */
export interface CashActivity extends Activity {
  cashFlowBucket: CashFlowBucket;
  assignments: ActivityTaxonomyAssignment[];
  splits: ActivitySplit[];
  /** Spending event tag from the `activity_events` join. `undefined` when untagged. */
  eventId?: string | null;
  /** The payee to show; absent when there is none or it was deleted. */
  payee?: PayeeSummary | null;
  /** What the bank or file called the other party. Not shown as the payee. */
  importedPayee?: string | null;
  /** The user set or cleared the payee by hand. */
  payeeByHand?: boolean;
  /** The payee row as stored: what puts the payee back after it is cleared. */
  payeeLink?: PayeeLinkState | null;
  /**
   * The payee name proposed from the bank text while there is no payee: as a
   * payee that already has it writes it, else as the text gives it.
   */
  suggestedPayeeName?: string | null;
  /** Transfer pair validity for effective TRANSFER_IN / TRANSFER_OUT rows. */
  transferLinkStatus?: TransferLinkStatus | null;
  /**
   * Signed cash movement in this row's own currency — positive when money
   * entered the account, negative when it left, zero when the row moved none.
   * Never converted. Produced by the same resolver that builds account cash
   * balances, so summing these agrees with the account page.
   */
  netAmount: number;
  /**
   * `netAmount` in the base currency, converted at this row's own date.
   * Absent when no conversion was asked for, or this currency has no rate.
   */
  netAmountBase?: number | null;
  /**
   * Signed contribution to spending totals in this row's own currency — the
   * spending-bucket amount with excluded-category portions removed, computed
   * server-side with the same allocator and exclusion index as the reports.
   * Absent only from rows produced by a backend that predates exclusions.
   */
  visibleSpendingAmount?: number;
  /** Posted income in this row’s currency after category exclusions. */
  visibleIncomeAmount?: number;
  /**
   * The account's cash after this row, in `cashBalanceCurrency`: only when
   * asked for and the search covers exactly one cash or credit-card account
   * that holds no securities.
   */
  cashBalance?: string;
  cashBalanceCurrency?: string;
}

/** A signed net in one currency. */
export interface CurrencyNet {
  currency: string;
  amount: number;
}

/** The net of a set of rows: always per currency, optionally also converted. */
export interface NetSummary {
  /** Uses no exchange rates, so it cannot be wrong. */
  byCurrency: CurrencyNet[];
  /**
   * One figure in the base currency. Absent when a single currency contributes
   * (the breakdown already is the total) or when some currency had no rate, so
   * a converted total would silently omit its rows.
   */
  converted?: CurrencyNet | null;
}

export interface CashActivitySearchResponse {
  items: CashActivity[];
  totalCount: number;
  /**
   * Net over the whole filtered set, summed server-side before pagination so it
   * covers rows this page does not carry. Only the first page has it.
   */
  net?: NetSummary | null;
  /**
   * Currency `netAmountBase` and `net.converted` are denominated in. Reported
   * by the server so a cached response stays correctly labelled even after the
   * base-currency setting changes.
   */
  baseCurrency?: string | null;
}
