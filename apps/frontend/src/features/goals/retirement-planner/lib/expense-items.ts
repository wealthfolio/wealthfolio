import i18next, { type TFunction } from "i18next";
import { generateId } from "@/lib/id";
import type { ExpenseBudget, ExpenseItem } from "../types";

const DEFAULT_ITEM_LABELS = ["Living", "Healthcare", "Housing", "Travel", "Other spending"];

function fallbackItemLabel(index: number) {
  return DEFAULT_ITEM_LABELS[index] ?? `Spending ${index + 1}`;
}

function cleanItemLabel(label: string | undefined, index: number) {
  if (!label || /^Spending\s+\d+$/i.test(label.trim())) {
    return fallbackItemLabel(index);
  }
  return label;
}

function normalizeOptionalAge(value: unknown) {
  return typeof value === "number" && Number.isFinite(value) ? value : undefined;
}

export function createExpenseItem(
  label: string,
  monthlyAmount = 0,
  patch: Partial<ExpenseItem> = {},
): ExpenseItem {
  return {
    id: patch.id ?? generateId(),
    label,
    monthlyAmount,
    essential: true,
    ...patch,
  };
}

export function defaultExpenseItems(): ExpenseItem[] {
  return [
    createExpenseItem("Living", 3000, { id: "living", essential: true }),
    createExpenseItem("Healthcare", 300, { id: "healthcare", essential: true }),
  ];
}

function normalizeItem(
  raw: Partial<ExpenseItem>,
  fallbackLabel: string,
  fallbackId: string,
  index = 0,
) {
  return {
    id: raw.id || fallbackId,
    label: cleanItemLabel(raw.label || fallbackLabel, index),
    monthlyAmount: raw.monthlyAmount ?? 0,
    inflationRate:
      typeof raw.inflationRate === "number" && Number.isFinite(raw.inflationRate)
        ? raw.inflationRate
        : undefined,
    startAge: normalizeOptionalAge(raw.startAge),
    endAge: normalizeOptionalAge(raw.endAge),
    essential: raw.essential,
    // Kept exactly as saved: a missing marker must not become a decision.
    appliesWhileSaving:
      typeof raw.appliesWhileSaving === "boolean" ? raw.appliesWhileSaving : undefined,
  };
}

export function normalizeExpenseBudget(raw: Partial<ExpenseBudget> | undefined): ExpenseBudget {
  if (Array.isArray(raw?.items)) {
    return {
      items: raw.items.map((item, index) =>
        normalizeItem(item, fallbackItemLabel(index), item.id || `expense-${index}`, index),
      ),
    };
  }

  return { items: defaultExpenseItems() };
}

export function expenseItems(expenses: ExpenseBudget): ExpenseItem[] {
  return normalizeExpenseBudget(expenses).items;
}

export function activeExpenseItems(expenses: ExpenseBudget, age: number): ExpenseItem[] {
  return expenseItems(expenses).filter((item) => isExpenseActiveAtAge(item, age));
}

export function isExpenseActiveAtAge(item: ExpenseItem, age: number) {
  return (
    (item.startAge === undefined || age >= item.startAge) &&
    (item.endAge === undefined || age < item.endAge)
  );
}

/**
 * Paid in a single year. The plan works in whole years, so that is one payment.
 * Same rule as `is_single_year` in the core retirement model.
 */
export function isOneTime(item: { startAge?: number; endAge?: number }) {
  return item.startAge !== undefined && item.endAge === item.startAge + 1;
}

/**
 * The saving-year marker is a confirmation given for a one-time amount. An item that
 * now repeats, or income that became a fund, loses it: the core refuses it there.
 */
export function withoutStaleSavingMarker<T extends { appliesWhileSaving?: boolean }>(
  item: T,
  oneTime: boolean,
): T {
  if (oneTime || item.appliesWhileSaving === undefined) return item;
  const { appliesWhileSaving: _stale, ...rest } = item;
  return rest as T;
}

/**
 * Over before retirement starts. The plan reads spending and income from then on,
 * except a one-time amount it was told to count at its own age.
 */
export function endsBeforeRetirement(item: { endAge?: number }, retirementStartAge: number) {
  return item.endAge !== undefined && item.endAge <= retirementStartAge;
}

/**
 * A confirmed one-time amount still ahead: the plan settles it at its age, retired or
 * not. Same rule as `settles_while_saving` in the core retirement model.
 */
export function countsWhileSaving(
  item: { startAge?: number; endAge?: number; appliesWhileSaving?: boolean },
  currentAge: number,
) {
  return (
    item.appliesWhileSaving === true &&
    isOneTime(item) &&
    item.startAge !== undefined &&
    item.startAge >= currentAge
  );
}

/** What to say of an item that is over before retirement starts. */
export function overBeforeRetirementLabel(counted: boolean, t: TFunction = i18next.t) {
  return counted
    ? t("goals:sidebar.before_retirement_counted")
    : t("goals:sidebar.before_retirement");
}

export function expenseAgeRangeLabel(
  item: ExpenseItem,
  horizonAge: number,
  t: TFunction = i18next.t,
) {
  const startAge = normalizeOptionalAge(item.startAge);
  const endAge = normalizeOptionalAge(item.endAge);
  if (isOneTime({ startAge, endAge })) {
    return t("goals:sidebar.once_at_age", { age: startAge });
  }
  const start =
    startAge === undefined
      ? t("goals:type.retirement")
      : t("goals:dashboard.age_label", { age: startAge });
  const end = endAge === undefined ? horizonAge : endAge;
  return `${start} → ${end}`;
}

export function totalMonthlyExpenseAtAge(expenses: ExpenseBudget, age: number) {
  return activeExpenseItems(expenses, age).reduce((sum, item) => sum + item.monthlyAmount, 0);
}
