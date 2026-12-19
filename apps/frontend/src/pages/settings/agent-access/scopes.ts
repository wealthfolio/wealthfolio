// Canonical agent-access token scopes shared by the web (server PAT) and
// desktop (Tauri) surfaces. The backend rejects unknown scopes, empty scope
// sets, and write scopes without their prerequisites; this module keeps the
// UI in sync with that contract.

import type { TFunction } from "i18next";

export type ScopeKey =
  | "accounts:read"
  | "holdings:read"
  | "performance:read"
  | "activities:read"
  | "financial-planning:read"
  | "health:read"
  | "classification:read"
  | "spending:read"
  | "spending:write"
  | "budget:write"
  | "activities:draft"
  | "activities:write"
  | "classification:suggest"
  | "classification:write"
  | "categorization:write"
  | "market-data:write"
  | "market-data:configure"
  | "accounts:write"
  | "holdings:write";

export type ScopeGroup = "read" | "write";

export interface ScopeMeta {
  key: ScopeKey;
  /** i18n key suffix under `settings:agentAccess.scope.<i18n>`. */
  i18n: string;
  group: ScopeGroup;
}

/** Ordered list of all scopes, grouped reads first then write/suggest. */
export const SCOPES: ScopeMeta[] = [
  { key: "accounts:read", i18n: "accounts_read", group: "read" },
  { key: "holdings:read", i18n: "holdings_read", group: "read" },
  { key: "performance:read", i18n: "performance_read", group: "read" },
  { key: "activities:read", i18n: "activities_read", group: "read" },
  { key: "financial-planning:read", i18n: "financial_planning_read", group: "read" },
  { key: "health:read", i18n: "health_read", group: "read" },
  { key: "classification:read", i18n: "classification_read", group: "read" },
  { key: "spending:read", i18n: "spending_read", group: "read" },
  { key: "activities:draft", i18n: "activities_draft", group: "write" },
  { key: "activities:write", i18n: "activities_write", group: "write" },
  { key: "classification:suggest", i18n: "classification_suggest", group: "write" },
  { key: "classification:write", i18n: "classification_write", group: "write" },
  { key: "categorization:write", i18n: "categorization_write", group: "write" },
  { key: "accounts:write", i18n: "accounts_write", group: "write" },
  { key: "market-data:write", i18n: "market_data_write", group: "write" },
  { key: "market-data:configure", i18n: "market_data_configure", group: "write" },
  { key: "spending:write", i18n: "spending_write", group: "write" },
  { key: "budget:write", i18n: "budget_write", group: "write" },
  { key: "holdings:write", i18n: "holdings_write", group: "write" },
];

/** The read scopes, in canonical order. */
export const READ_SCOPES: ScopeKey[] = SCOPES.filter((scope) => scope.group === "read").map(
  (scope) => scope.key,
);

export interface ScopePreset {
  key: string;
  /** i18n key suffix under `settings:agentAccess.preset.<i18n>`. */
  i18n: string;
  scopes: ScopeKey[];
}

/** Named presets. Order matters for "summarize to preset name" matching. */
export const SCOPE_PRESETS: ScopePreset[] = [
  {
    key: "read-only",
    i18n: "read_only",
    scopes: [...READ_SCOPES],
  },
  { key: "spending-view", i18n: "spending_view", scopes: ["spending:read"] },
  {
    key: "spending-organize",
    i18n: "spending_organize",
    scopes: ["spending:read", "spending:write"],
  },
  { key: "spending-budgets", i18n: "spending_budgets", scopes: ["spending:read", "budget:write"] },
  {
    key: "read-activity-draft",
    i18n: "read_activity_draft",
    scopes: [...READ_SCOPES, "activities:draft"],
  },
  {
    key: "read-activity-write",
    i18n: "read_activity_write",
    scopes: [...READ_SCOPES, "activities:draft", "activities:write"],
  },
  {
    key: "read-activity-write-classification-suggest",
    i18n: "read_activity_write_classification_suggest",
    scopes: [
      ...READ_SCOPES,
      "activities:draft",
      "activities:write",
      "classification:suggest",
      "classification:write",
      "categorization:write",
      "accounts:write",
    ],
  },
];

const SCOPE_I18N = new Map(SCOPES.map((scope) => [scope.key, scope.i18n]));

/** Human label for a scope key; falls back to the raw key for unknown scopes. */
export function scopeLabel(t: TFunction, key: string): string {
  const suffix = SCOPE_I18N.get(key as ScopeKey);
  return suffix ? t(`settings:agentAccess.scope.${suffix}.label`) : key;
}

/** Human description for a scope key; falls back to the raw key for unknown scopes. */
export function scopeDescription(t: TFunction, key: string): string {
  const suffix = SCOPE_I18N.get(key as ScopeKey);
  return suffix ? t(`settings:agentAccess.scope.${suffix}.description`) : key;
}

/** Localized label for a preset. */
export function presetLabel(t: TFunction, preset: ScopePreset): string {
  return t(`settings:agentAccess.preset.${preset.i18n}`);
}

/**
 * Apply dependency rules. Returns scopes in canonical order with duplicates removed.
 */
export function applyScopeDependencies(scopes: Iterable<string>): ScopeKey[] {
  const set = new Set<string>(scopes);
  if (set.has("activities:write")) {
    set.add("activities:draft");
  }
  if (set.has("classification:write")) {
    set.add("classification:suggest");
  }
  if (set.has("market-data:write") || set.has("holdings:write")) {
    set.add("holdings:read");
  }
  if (set.has("accounts:write")) {
    set.add("accounts:read");
  }
  if (set.has("spending:write") || set.has("budget:write")) {
    set.add("spending:read");
  }
  return SCOPES.filter((scope) => set.has(scope.key)).map((scope) => scope.key);
}

/** Returns the preset whose scope set exactly matches `scopes`, if any. */
export function matchPreset(scopes: string[]): ScopePreset | undefined {
  const target = new Set(scopes);
  return SCOPE_PRESETS.find(
    (preset) =>
      preset.scopes.length === target.size && preset.scopes.every((scope) => target.has(scope)),
  );
}
