/** "payee" matches the payee `matchPayeeId` names; its pattern is not used. */
export type RuleMatchType = "contains" | "starts_with" | "exact" | "regex" | "payee";

/** Decisions from the existing rule writer, including matches that could not be applied. */
export interface CategorizationRunSummary {
  matched: number;
  /** Transactions whose payee changed. The rest counts only categories. */
  payeesChanged: number;
  eligible: number;
  changed: number;
  protectedSplits: number;
  protectedManual: number;
  skippedExisting: number;
  unchanged: number;
  incompatible: number;
  withoutTarget: number;
}

/** Amount condition operator. Compares against the activity's unsigned amount. */
export type RuleAmountOp = "eq" | "gt" | "gte" | "lt" | "lte" | "between";

export interface CategorizationRule {
  id: string;
  name: string;
  pattern: string;
  matchType: RuleMatchType;
  taxonomyId?: string | null;
  categoryId?: string | null;
  activityType?: string | null;
  /** Optional amount condition; amountValue2 is the upper bound for "between". */
  amountOp?: RuleAmountOp | null;
  amountValue?: number | null;
  amountValue2?: number | null;
  priority: number;
  isGlobal: boolean;
  accountId?: string | null;
  /** The payee the rule sets. */
  payeeId?: string | null;
  /** The payee a rule of type "payee" matches. */
  matchPayeeId?: string | null;
  /** Preset provenance — NULL/undefined for user-created rules. */
  presetId?: string | null;
  presetRuleKey?: string | null;
  presetVersion?: string | null;
  /** True when the user has edited a preset-sourced rule. */
  presetModified?: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface NewCategorizationRule {
  id?: string | null;
  name: string;
  pattern: string;
  matchType?: RuleMatchType;
  taxonomyId?: string | null;
  categoryId?: string | null;
  activityType?: string | null;
  amountOp?: RuleAmountOp | null;
  amountValue?: number | null;
  amountValue2?: number | null;
  priority?: number;
  isGlobal?: boolean;
  accountId?: string | null;
  payeeId?: string | null;
  matchPayeeId?: string | null;
  presetId?: string | null;
  presetRuleKey?: string | null;
  presetVersion?: string | null;
}

/** What a rule not yet saved would match among the spending transactions. */
export interface RulePreview {
  matchCount: number;
  /** Of those, the ones that show another payee than the one the rule sets. */
  otherPayeeCount: number;
  /** Of those, the ones without a payee that the rule would give its payee. */
  withoutPayeeCount: number;
  /** Of those, the uncategorized ones that saving the rule would categorize. */
  uncategorizedCount: number;
  /** The newest of them. */
  examples: RulePreviewRow[];
}

/** The rule to offer after the user chose a transaction's category. */
export interface RuleOffer {
  /** The rule that decides the transaction's category now. */
  winningRule: CategorizationRule | null;
  /** The merchant's own rule, to change instead of adding one. */
  ownRule: CategorizationRule | null;
  /** The priority at which the offered rule decides the transaction. */
  priority: number;
  /** What a new rule matches when the transaction has no payee. */
  text: { pattern: string; name: string } | null;
}

export interface RulePreviewRow {
  activityId: string;
  date: string;
  /** The imported payee name, else the description, else the notes. */
  text: string | null;
  amount: number | null;
  currency: string;
  /** The payee shown for it. */
  payeeId: string | null;
}

export interface UpdateCategorizationRule {
  name?: string;
  pattern?: string;
  matchType?: RuleMatchType;
  taxonomyId?: string | null;
  categoryId?: string | null;
  activityType?: string | null;
  /** Explicit null clears the amount condition. */
  amountOp?: RuleAmountOp | null;
  amountValue?: number | null;
  amountValue2?: number | null;
  priority?: number;
  isGlobal?: boolean;
  accountId?: string | null;
  /** Explicit null clears a payee. */
  payeeId?: string | null;
  matchPayeeId?: string | null;
}

export interface RulePresetSummary {
  presetId: string;
  presetVersion: string;
  name: string;
  description?: string | null;
  language?: string | null;
  ruleCount: number;
  installed: boolean;
  installedVersion?: string | null;
}

export interface ImportPresetResult {
  presetId: string;
  presetVersion: string;
  added: number;
  updated: number;
  skippedExisting: number;
  skippedUnknownCategory: number;
  total: number;
}

export interface RemovePresetResult {
  presetId: string;
  removed: number;
  keptModified: number;
}
