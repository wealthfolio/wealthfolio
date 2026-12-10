/** A payee as shown beside a transaction. */
export interface PayeeSummary {
  id: string;
  name: string;
  brandKey?: string | null;
  /** Ticker symbol whose bundled logo is the brand's. */
  brandLogo?: string | null;
  icon?: string | null;
  color?: string | null;
}

export interface Payee extends PayeeSummary {
  /** Payees merged into this one, which rules and links may still name. */
  mergedIds: string[];
}

/** What a payee's Spending transactions add up to, in the base currency. */
export interface PayeeUsage {
  payeeId: string;
  transactionCount: number;
  /** Less refunds, without excluded categories. */
  spent: number;
  income: number;
  /** RFC3339. */
  lastDate: string;
  /** The names sources gave this payee, most frequent first. */
  importedNames: string[];
  /** An amount has no exchange rate and is left out. */
  missingRates: boolean;
}

/** A bank text that finds a payee, with how many of its transactions carry it. */
export interface PayeeBankText {
  text: string;
  transactionCount: number;
}

/** How a payee's history finds it for a new transaction. */
export interface PayeeMatching {
  /** Most transactions first. */
  texts: PayeeBankText[];
  /** The payee's transactions whose text would not find it again. */
  unmatchedCount: number;
  /** Words of its name to offer as a "contains" rule, when its texts keep changing. */
  suggestedPattern: string | null;
  /** A few of those texts, newest first: what the offered rule is for. */
  unmatchedExamples: string[];
}

/** A payee proposed for transactions without one, grouped by their bank text. */
export interface PayeeSuggestion {
  /** Groups the transactions; sent back to accept. */
  key: string;
  name: string;
  /** The payee that already has this name. */
  payeeId?: string | null;
  transactionCount: number;
  /** Amounts without their sign, in the base currency. */
  total: number;
  /** An amount has no exchange rate and is left out. */
  missingRates: boolean;
  /** The bank texts, most frequent first. */
  texts: string[];
  /** Every text says money was moved: it may name the user's own account. */
  transfer: boolean;
  /** The transactions it covers. */
  activityIds: string[];
}

export interface AcceptedPayeeSuggestion {
  key: string;
  name: string;
}

/** What accepting a suggestion set; sent back to undo it. */
export interface AppliedPayeeSuggestion {
  payeeId: string;
  created: boolean;
  activityIds: string[];
}

export interface NewPayee {
  name: string;
  icon?: string | null;
  color?: string | null;
}

/** An omitted field is left as it is; null clears it. */
export interface UpdatePayee {
  name?: string;
  brandKey?: string | null;
  icon?: string | null;
  color?: string | null;
}

export interface PayeeBrand {
  key: string;
  name: string;
  logo?: string | null;
}

/** A payee a form holds: one that exists, or a name to create on save. */
export type PayeeValue = { id: string } | { name: string };

/** The payee and source of a transaction's payee row, as stored. */
export interface PayeeLinkState {
  payeeId: string | null;
  source: string;
}

/**
 * A transaction whose payee the user cleared, and the payee row it had
 * before; sent back to put the payee back.
 */
export interface ClearedPayee {
  activityId: string;
  link: PayeeLinkState | null;
}

/** A transaction's payee as the user set it by hand; null when they cleared it. */
export interface HandPayee {
  activityId: string;
  payeeId: string | null;
}
