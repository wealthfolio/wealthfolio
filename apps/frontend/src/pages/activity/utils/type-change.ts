import { isCashSymbol } from "@/lib/activity-utils";
import { ActivityType, isLiabilityAccountType } from "@/lib/constants";
import type { ActivityDetails } from "@/lib/types";
import { hasStoredCustomTradeAmount } from "../components/mobile-forms/mobile-activity-utils";

export type ChargeKind = "fee" | "tax";

export interface DroppedCharge {
  kind: ChargeKind;
  amount: number;
  /** Shown to the user before saving; a charge that repeats the amount goes silently. */
  notice: boolean;
}

const absValue = (value: unknown): number => {
  const number = Math.abs(Number(value ?? 0));
  return Number.isFinite(number) ? number : 0;
};

/**
 * The charges the picked type's form shows. Fee and tax forms show one charge
 * as their amount, the one their defaults read (tax before fee).
 */
function shownCharges(pickedType: string, fee: number, tax: number): ChargeKind[] {
  switch (pickedType) {
    case ActivityType.BUY:
    case ActivityType.SELL:
      return ["fee", "tax"];
    case ActivityType.DIVIDEND:
    case ActivityType.INTEREST:
      return ["tax"];
    case ActivityType.FEE:
      return fee > 0 ? ["fee"] : [];
    case ActivityType.TAX:
      return tax > 0 ? ["tax"] : fee > 0 ? ["fee"] : [];
    default:
      return [];
  }
}

/**
 * The stored fee and tax that a change to `pickedType` removes: the new form
 * doesn't show them, so keeping them would leave money the user can't see in
 * contributions and totals. A fee or tax row that stores its charge in the
 * amount too keeps it there, so that duplicate is dropped without a notice.
 */
export function chargesDroppedByTypeChange(
  activity: Partial<ActivityDetails> | undefined,
  pickedType: string,
): DroppedCharge[] {
  if (!activity) return [];
  const fee = absValue(activity.fee);
  const tax = absValue(activity.tax);
  const amount = absValue(activity.amount);
  const shown = shownCharges(pickedType, fee, tax);
  const charges: [ChargeKind, number][] = [
    ["fee", fee],
    ["tax", tax],
  ];
  return charges
    .filter(([kind, value]) => value > 0 && !shown.includes(kind))
    .map(([kind, value]) => {
      const repeatsAmount =
        value === amount &&
        ((activity.activityType === ActivityType.FEE && kind === "fee") ||
          (activity.activityType === ActivityType.TAX && kind === "tax"));
      return { kind, amount: value, notice: !repeatsAmount };
    });
}

const isTrade = (type: string | undefined) =>
  type === ActivityType.BUY || type === ActivityType.SELL;

/**
 * The stored row as the picked type's form reads it. Two stored amounts don't carry over: a
 * split's is its ratio, and a trade's calculated total has the fees on the other side, so the
 * form calculates it again. A trade total the user typed stays.
 */
export function activityForTypeChange(
  activity: Partial<ActivityDetails> | undefined,
  pickedType: string,
): Partial<ActivityDetails> | undefined {
  if (!activity) return activity;
  const amountIsRatio =
    activity.activityType === ActivityType.SPLIT || pickedType === ActivityType.SPLIT;
  const totalIsCalculated =
    isTrade(activity.activityType) && isTrade(pickedType) && !hasStoredCustomTradeAmount(activity);
  return amountIsRatio || totalIsCalculated ? { ...activity, amount: null } : activity;
}

const ASSETLESS_TYPES: readonly string[] = [
  ActivityType.DEPOSIT,
  ActivityType.WITHDRAWAL,
  ActivityType.FEE,
  ActivityType.TAX,
  ActivityType.CREDIT,
];

function hasStoredAsset(activity: Partial<ActivityDetails> | undefined): boolean {
  return !!activity?.assetId && !isCashSymbol(activity.assetId);
}

const SECURITIES_TRANSFER_EXCLUDED_TYPES: readonly string[] = ["DEPOSIT", "WITHDRAWAL"];

/**
 * Types a credit card account can't hold. It takes withdrawals (charges),
 * credits, fees, interest and transfers.
 */
const CARD_EXCLUDED_TYPES: readonly string[] = [
  "DEPOSIT",
  "TAX",
  "BUY",
  "SELL",
  "DIVIDEND",
  "SPLIT",
  "ADJUSTMENT",
  "CONVERSION",
];

/**
 * Types a saved row can't change to because the save would refuse them: only a cash
 * transfer can become a deposit or withdrawal, and a credit card holds none of the
 * types its account doesn't support.
 */
export function excludedTypeChanges(
  activity: Partial<ActivityDetails> | undefined,
  accountType: string | undefined,
): string[] {
  const isTransfer =
    activity?.activityType === ActivityType.TRANSFER_IN ||
    activity?.activityType === ActivityType.TRANSFER_OUT;
  return [
    ...(isTransfer && hasStoredAsset(activity) ? SECURITIES_TRANSFER_EXCLUDED_TYPES : []),
    ...(isLiabilityAccountType(accountType) ? CARD_EXCLUDED_TYPES : []),
  ];
}

/** A trade changed to a transfer moves its shares: it opens as a securities transfer. */
export function opensAsSecuritiesTransfer(activity: Partial<ActivityDetails> | undefined): boolean {
  return (
    hasStoredAsset(activity) &&
    (activity?.activityType === ActivityType.BUY || activity?.activityType === ActivityType.SELL)
  );
}

/** Money or shares coming into the account open as an incoming transfer. */
export function transferDirectionAfterTypeChange(activityType: string | undefined): "in" | "out" {
  switch (activityType) {
    case ActivityType.DEPOSIT:
    case ActivityType.CREDIT:
    case ActivityType.INTEREST:
    case ActivityType.DIVIDEND:
    case ActivityType.BUY:
      return "in";
    default:
      return "out";
  }
}

/** Whether a change to `pickedType` opens a form without the stored asset. */
export function typeChangeDropsAsset(
  activity: Partial<ActivityDetails> | undefined,
  pickedType: string,
): boolean {
  if (!hasStoredAsset(activity)) return false;
  if (ASSETLESS_TYPES.includes(pickedType)) return true;
  return pickedType === "TRANSFER" && !opensAsSecuritiesTransfer(activity);
}
