import type { BudgetSnapshot } from "@/features/spending/types/budget";
import type { CashActivity } from "@/features/spending/types/cash-activity";
import type {
  EventSpendingSummary,
  EventType,
  SpendingEvent,
} from "@/features/spending/types/event";
import type { SpendingInsight } from "@/features/spending/types/insight";
import type { MonthlyReport } from "@/features/spending/types/report";
import type {
  NewSubscription,
  PaymentDirection,
  SubscriptionCadence,
  SubscriptionStatus,
  SubscriptionTotals,
} from "@/features/spending/types/subscription";
import type { CalculationQuality, SpendingToolContext } from "./spending-card-shared";

/** Results of the assistant's Spending read tools (`crates/agent-tools/src/tools/spending_reads.rs`). */

export type GetSpendingContextOutput = SpendingToolContext;

export interface ListSpendingEventsOutput {
  events: SpendingEvent[];
  eventTypes: EventType[];
}

export interface SpendingInsightOutput {
  context: SpendingToolContext;
  insight: SpendingInsight & { calculationQuality?: CalculationQuality };
}

export interface SpendingReportOutput {
  context: SpendingToolContext;
  period: { startDate: string; endDate: string; currency: string };
  report: MonthlyReport & {
    current: MonthlyReport["current"] & { calculationQuality?: CalculationQuality };
  };
}

/** Category allocation of one transaction; `amount` is a decimal string. */
export interface EffectiveCategoryAllocation {
  taxonomyId: string;
  categoryId: string;
  amount: string;
}

export interface SpendingTransaction extends CashActivity {
  effectiveAllocations: EffectiveCategoryAllocation[];
  hasHiddenAssignment: boolean;
}

export interface SearchSpendingTransactionsOutput {
  context: SpendingToolContext;
  items: SpendingTransaction[];
  totalCount: number;
  offset: number;
  limit: number;
  hasMore: boolean;
}

export interface GetBudgetOutput {
  context: SpendingToolContext;
  budget: BudgetSnapshot & {
    computed: BudgetSnapshot["computed"] & { calculationQuality?: CalculationQuality };
  };
}

export interface EventSpendingSummariesOutput {
  context: SpendingToolContext;
  period: { startDate?: string | null; endDate?: string | null; currency: string };
  summaries: (EventSpendingSummary & { calculationQuality?: CalculationQuality })[];
}

/** Results of the payee and recurring tools (`spending_payees.rs`, `spending_recurring.rs`). */

export interface PayeeRow {
  id: string;
  name: string;
  transactionCount: number;
  spent: number;
  income: number;
  lastDate: string | null;
  importedNames: string[];
  missingRates: boolean;
}

export interface ListPayeesOutput {
  context: SpendingToolContext;
  currency: string;
  payees: PayeeRow[];
  totalCount: number;
  offset: number;
  limit: number;
  hasMore: boolean;
}

export interface RecurringPaymentRow {
  id: string;
  payee: { id: string; name: string };
  direction: PaymentDirection;
  status: SubscriptionStatus;
  currency: string;
  cadence: SubscriptionCadence;
  expectedAmount: number;
  /** The price its latest payments moved to, not accepted yet. */
  newAmount?: number | null;
  nextDate: string | null;
}

export interface RecurringProposalRow {
  payee: { id: string; name: string };
  direction: PaymentDirection;
  currency: string;
  cadence: SubscriptionCadence;
  anchorDate: string;
  expectedAmount: number;
  nextDate: string;
  paymentCount: number;
}

export interface GetRecurringPaymentsOutput {
  context: SpendingToolContext;
  currency: string;
  totals: SubscriptionTotals[];
  subscriptions: RecurringPaymentRow[];
  proposals: RecurringProposalRow[];
}

/** What a card adds to a review's result once the user saved it. */
export interface ReviewedDraft {
  draftStatus?: "applied";
  submittedAt?: string;
}

export interface PayeeChangeOutput extends ReviewedDraft {
  change: {
    action: "rename" | "merge" | "delete";
    payeeId: string;
    expectedName: string;
    name?: string | null;
    targetPayeeId?: string | null;
    expectedTargetName?: string | null;
  };
  /** What the change reaches; `recurringCount` only for a delete. */
  counts?: PayeeChangeCounts;
  /** The merge target's, for a merge. */
  targetCounts?: PayeeChangeCounts | null;
}

export interface PayeeChangeCounts {
  transactionCount: number;
  ruleCount: number;
  recurringCount?: number;
  mergedCount: number;
}

export interface TransactionPayeesOutput extends ReviewedDraft {
  /** Sets `payeeId`, creates `newPayeeName`, or clears the payee when both are null. */
  change: {
    payeeId: string | null;
    newPayeeName: string | null;
    expected: { activityId: string; payeeId: string | null }[];
  };
  payeeName: string | null;
  createsPayee: boolean;
  transactions: {
    activityId: string;
    date: string;
    amount: number | null;
    /** Signed: negative when money left the account. */
    netAmount?: number;
    currency: string;
    /** The source's statement text. */
    description?: string | null;
    notes?: string | null;
    payeeId: string | null;
    payeeName: string | null;
  }[];
}

export interface RecurringChangeOutput extends ReviewedDraft {
  change:
    | { decide: NewSubscription }
    | {
        update: {
          subscriptionId: string;
          patch: { status?: SubscriptionStatus | null; expectedAmount?: number | null };
          currentStatus: SubscriptionStatus;
          currentAmount: number;
        };
      };
  summary: string;
  payee?: { id: string; name: string };
  nextDate?: string | null;
  paymentCount?: number;
  /** For a saved subscription. */
  currency?: string;
  direction?: PaymentDirection;
  cadence?: SubscriptionCadence;
}
