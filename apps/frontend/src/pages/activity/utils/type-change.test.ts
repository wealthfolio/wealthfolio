import { describe, expect, it } from "vitest";

import { ActivityType } from "@/lib/constants";
import type { ActivityDetails } from "@/lib/types";

import {
  activityForTypeChange,
  chargesDroppedByTypeChange,
  opensAsSecuritiesTransfer,
  transferDirectionAfterTypeChange,
  typeChangeDropsAsset,
} from "./type-change";

const row = (fields: Partial<ActivityDetails>): Partial<ActivityDetails> => ({
  id: "row-1",
  amount: "100",
  fee: null,
  tax: null,
  ...fields,
});

describe("activityForTypeChange", () => {
  const sell = row({
    activityType: ActivityType.SELL,
    quantity: "5",
    unitPrice: "23",
    fee: "1",
    amount: "114",
    currency: "USD",
  });

  it("calculates a trade's total again when the side changes", () => {
    expect(activityForTypeChange(sell, ActivityType.BUY)?.amount).toBeNull();
    const buy = { ...sell, activityType: ActivityType.BUY, amount: "116" };
    expect(activityForTypeChange(buy, ActivityType.SELL)?.amount).toBeNull();
  });

  it("keeps a total the user typed, and a trade's total under another type", () => {
    expect(activityForTypeChange({ ...sell, amount: "120" }, ActivityType.BUY)?.amount).toBe("120");
    expect(activityForTypeChange(sell, ActivityType.DEPOSIT)?.amount).toBe("114");
  });

  it("does not take a split's ratio for an amount, or an amount for a ratio", () => {
    const split = row({ activityType: ActivityType.SPLIT, amount: "2" });
    expect(activityForTypeChange(split, ActivityType.DIVIDEND)?.amount).toBeNull();
    const dividend = row({ activityType: ActivityType.DIVIDEND });
    expect(activityForTypeChange(dividend, ActivityType.SPLIT)?.amount).toBeNull();
  });
});

describe("chargesDroppedByTypeChange", () => {
  it("drops a buy's fee and tax when it becomes a deposit, with a notice", () => {
    const buy = row({ activityType: ActivityType.BUY, fee: "5", tax: "1.5" });
    expect(chargesDroppedByTypeChange(buy, ActivityType.DEPOSIT)).toEqual([
      { kind: "fee", amount: 5, notice: true },
      { kind: "tax", amount: 1.5, notice: true },
    ]);
  });

  it("keeps the charges the new form shows", () => {
    const buy = row({ activityType: ActivityType.BUY, fee: "5", tax: "1.5" });
    expect(chargesDroppedByTypeChange(buy, ActivityType.SELL)).toEqual([]);
    expect(chargesDroppedByTypeChange(buy, ActivityType.DIVIDEND)).toEqual([
      { kind: "fee", amount: 5, notice: true },
    ]);
    // A tax form shows the tax as its amount; the fee has no field there.
    expect(chargesDroppedByTypeChange(buy, ActivityType.TAX)).toEqual([
      { kind: "fee", amount: 5, notice: true },
    ]);
  });

  it("clears a fee row's fee that repeats its amount without a notice", () => {
    const fee = row({ activityType: ActivityType.FEE, amount: "5", fee: "5" });
    expect(chargesDroppedByTypeChange(fee, ActivityType.WITHDRAWAL)).toEqual([
      { kind: "fee", amount: 5, notice: false },
    ]);
    const differing = row({ activityType: ActivityType.FEE, amount: "5", fee: "4" });
    expect(chargesDroppedByTypeChange(differing, ActivityType.WITHDRAWAL)).toEqual([
      { kind: "fee", amount: 4, notice: true },
    ]);
  });

  it("drops nothing when there is no charge", () => {
    expect(
      chargesDroppedByTypeChange(row({ activityType: ActivityType.DEPOSIT }), "TRANSFER"),
    ).toEqual([]);
  });
});

describe("type changes into a transfer", () => {
  it("opens money coming in as an incoming transfer", () => {
    for (const type of [
      ActivityType.DEPOSIT,
      ActivityType.CREDIT,
      ActivityType.INTEREST,
      ActivityType.DIVIDEND,
      ActivityType.BUY,
    ]) {
      expect(transferDirectionAfterTypeChange(type)).toBe("in");
    }
    for (const type of [ActivityType.WITHDRAWAL, ActivityType.FEE, ActivityType.SELL]) {
      expect(transferDirectionAfterTypeChange(type)).toBe("out");
    }
  });

  it("opens a trade as a transfer of its shares and keeps its asset", () => {
    const buy = row({ activityType: ActivityType.BUY, assetId: "SEC-1" });
    expect(opensAsSecuritiesTransfer(buy)).toBe(true);
    expect(typeChangeDropsAsset(buy, "TRANSFER")).toBe(false);
    const dividend = row({ activityType: ActivityType.DIVIDEND, assetId: "SEC-1" });
    expect(opensAsSecuritiesTransfer(dividend)).toBe(false);
    expect(typeChangeDropsAsset(dividend, "TRANSFER")).toBe(true);
  });
});

describe("typeChangeDropsAsset", () => {
  it("drops a stored asset only for types without one", () => {
    const buy = row({ activityType: ActivityType.BUY, assetId: "SEC-1" });
    expect(typeChangeDropsAsset(buy, ActivityType.DEPOSIT)).toBe(true);
    expect(typeChangeDropsAsset(buy, ActivityType.INTEREST)).toBe(false);
    const cash = row({ activityType: ActivityType.DEPOSIT, assetId: "$CASH-USD" });
    expect(typeChangeDropsAsset(cash, ActivityType.WITHDRAWAL)).toBe(false);
  });
});
