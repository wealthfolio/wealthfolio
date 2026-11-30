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
