import type { PayeeSummary } from "./payee";

export type PaymentDirection = "outflow" | "inflow";
export type SubscriptionCadence = "weekly" | "biweekly" | "monthly" | "quarterly" | "yearly";
export type SubscriptionStatus = "active" | "paused" | "cancelled" | "dismissed";

/** What a subscription and a found series have in common. */
interface SeriesTerms {
  direction: PaymentDirection;
  currency: string;
  cadence: SubscriptionCadence;
  /** YYYY-MM-DD. */
  anchorDate: string;
  expectedAmount: number;
}

/** The user's decision about a recurring payment. */
export interface Subscription extends SeriesTerms {
  id: string;
  payeeId: string;
  status: SubscriptionStatus;
  /** Any amount on a day it is due pays it, and no other amount is a new price. */
  varies: boolean;
}

/** Confirms a found series as active, or dismisses it. */
export interface NewSubscription extends SeriesTerms {
  payeeId: string;
  status: "active" | "dismissed";
  /** The payments it was found from or made from, which are kept with it. */
  activityIds?: string[];
  varies?: boolean;
}

/** An omitted field is left as it is. */
export interface UpdateSubscription {
  status?: SubscriptionStatus;
  expectedAmount?: number;
  cadence?: SubscriptionCadence;
  /** YYYY-MM-DD: any day it is due; the others follow from it. */
  anchorDate?: string;
  varies?: boolean;
}

/** The most a recurring payment can expect; the backend refuses more. */
export const MAX_EXPECTED_AMOUNT = 1_000_000_000_000;

/** A payment at another price than the one before it. */
export interface PriceChange {
  /** YYYY-MM-DD, the user's day. */
  date: string;
  from: number;
  to: number;
}

export interface SeriesPayment {
  activityId: string;
  /** YYYY-MM-DD, the user's day. */
  date: string;
  amount: number;
}

export interface SubscriptionView extends Subscription {
  payee: PayeeSummary;
  /** YYYY-MM-DD. Only for an active subscription, as the next two. */
  nextDate: string | null;
  /** An expected payment that was not found. */
  late: {
    /** YYYY-MM-DD. */
    expectedDate: string;
    /** False when the account has nothing from that day yet. */
    imported: boolean;
  } | null;
  /** What the last payments were, when they agree on another amount. */
  newAmount: number | null;
  lastPayment: SeriesPayment | null;
  /** The same series saved again, which merging deletes, without dismissed ones. */
  duplicateIds: string[];
  /** The payments found for it, oldest first, from the last two years. */
  payments: SeriesPayment[];
  /** Where a payment does not agree with the one before it, oldest first. */
  priceChanges: PriceChange[];
  /** What its amount, the new one while one is offered, comes to in a year. */
  yearlyAmount: number;
  /** The category of the last payment, if it has one. */
  categoryId: string | null;
  /** For an active one, YYYY-MM-DD days it is due from the first of this month, for a year. */
  dueDates: string[];
}

/** A recurring payment that was found, with no decision yet. */
export interface SubscriptionProposal extends SeriesTerms {
  payee: PayeeSummary;
  /** YYYY-MM-DD. */
  nextDate: string;
  /** Oldest first. */
  payments: SeriesPayment[];
}

export interface SubscriptionTotals {
  direction: PaymentDirection;
  count: number;
  /** In the base currency. Null unless every subscription has a rate. */
  monthly: number | null;
  yearly: number | null;
  byCurrency: { currency: string; monthly: number; count: number }[];
  withoutRate: number;
  /**
   * This month, in the base currency: what was paid, and what is still
   * expected before it ends. Null unless every subscription has a rate.
   */
  thisMonth: { paid: number; left: number } | null;
}

export interface SubscriptionsOverview {
  /** The base currency. */
  currency: string;
  /** Active ones first, by their next date. */
  subscriptions: SubscriptionView[];
  /** The last one dismissed first. */
  dismissed: SubscriptionView[];
  proposals: SubscriptionProposal[];
  /** Of the active subscriptions. */
  totals: SubscriptionTotals[];
}
