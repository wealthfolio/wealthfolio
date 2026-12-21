import { describe, it, expect } from "vitest";
import { buyFormSchema } from "../buy-form";
import { sellFormSchema } from "../sell-form";
import { depositFormSchema } from "../deposit-form";
import { withdrawalFormSchema } from "../withdrawal-form";
import { dividendFormSchema, type DividendFormValues } from "../dividend-form";
import { transferFormSchema } from "../transfer-form";
import { splitFormSchema } from "../split-form";
import { feeFormSchema } from "../fee-form";
import { interestFormSchema, type InterestFormValues } from "../interest-form";
import { taxFormSchema } from "../tax-form";
import { CreditForm, creditFormSchema, type CreditFormValues } from "../credit-form";
import {
  AdjustmentForm,
  adjustmentFormSchema,
  type AdjustmentFormValues,
} from "../adjustment-form";
import { newActivitySchema } from "../schemas";
import { ACTIVITY_FORM_CONFIG } from "../../../config/activity-form-config";
import { ACTIVITY_SUBTYPES, ActivityType, METADATA_CONTRACT_MULTIPLIER } from "@/lib/constants";

describe("Form Schemas Validation", () => {
  describe("adjustment form", () => {
    it("is registered as an editable desktop activity", () => {
      expect(ACTIVITY_FORM_CONFIG.ADJUSTMENT.component).toBe(AdjustmentForm);
    });

    it("accepts calculation-neutral cash adjustments without an asset", () => {
      const result = adjustmentFormSchema.safeParse({
        adjustmentMode: "cash",
        accountId: "acc-123",
        activityDate: new Date(),
        amount: 0,
        currency: "USD",
        subtype: "CASH_SWEEP",
      });

      expect(result.success).toBe(true);
    });

    it("requires a symbol for security adjustments", () => {
      const result = adjustmentFormSchema.safeParse({
        adjustmentMode: "securities",
        accountId: "acc-123",
        activityDate: new Date(),
        quantity: 1,
        unitPrice: 0,
        currency: "USD",
      });

      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues).toEqual(
          expect.arrayContaining([expect.objectContaining({ path: ["assetId"] })]),
        );
      }
    });

    it("requires positive quantity for option expiry", () => {
      const result = adjustmentFormSchema.safeParse({
        adjustmentMode: "securities",
        accountId: "acc-123",
        activityDate: new Date(),
        assetId: "AAPL260116C00200000",
        quantity: 0,
        unitPrice: 0,
        currency: "USD",
        subtype: ACTIVITY_SUBTYPES.OPTION_EXPIRY,
      });

      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues).toEqual(
          expect.arrayContaining([expect.objectContaining({ path: ["quantity"] })]),
        );
      }
    });

    it("rejects option expiry for a known non-option security", () => {
      const result = adjustmentFormSchema.safeParse({
        adjustmentMode: "securities",
        accountId: "acc-123",
        activityDate: new Date(),
        assetId: "AAPL",
        symbolInstrumentType: "EQUITY",
        quantity: 1,
        unitPrice: 0,
        currency: "USD",
        subtype: ACTIVITY_SUBTYPES.OPTION_EXPIRY,
      });

      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues).toEqual(
          expect.arrayContaining([expect.objectContaining({ path: ["assetId"] })]),
        );
      }
    });

    it.each([ACTIVITY_SUBTYPES.RETURN_OF_CAPITAL, ACTIVITY_SUBTYPES.NOTIONAL_DISTRIBUTION])(
      "accepts a %s on a security with an amount and no quantity",
      (subtype) => {
        const result = adjustmentFormSchema.safeParse({
          adjustmentMode: "securities",
          accountId: "acc-123",
          activityDate: new Date(),
          assetId: "XEQT.TO",
          amount: 12.5,
          currency: "CAD",
          subtype,
        });

        expect(result.success).toBe(true);
      },
    );

    it.each([ACTIVITY_SUBTYPES.RETURN_OF_CAPITAL, ACTIVITY_SUBTYPES.NOTIONAL_DISTRIBUTION])(
      "requires a positive amount for a %s",
      (subtype) => {
        const result = adjustmentFormSchema.safeParse({
          adjustmentMode: "securities",
          accountId: "acc-123",
          activityDate: new Date(),
          assetId: "XEQT.TO",
          amount: 0,
          currency: "CAD",
          subtype,
        });

        expect(result.success).toBe(false);
        if (!result.success) {
          expect(result.error.issues).toEqual(
            expect.arrayContaining([expect.objectContaining({ path: ["amount"] })]),
          );
        }
      },
    );

    it("requires a security for a return of capital", () => {
      const result = adjustmentFormSchema.safeParse({
        adjustmentMode: "cash",
        accountId: "acc-123",
        activityDate: new Date(),
        amount: 12.5,
        currency: "CAD",
        subtype: ACTIVITY_SUBTYPES.RETURN_OF_CAPITAL,
      });

      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues).toEqual(
          expect.arrayContaining([expect.objectContaining({ path: ["assetId"] })]),
        );
      }
    });

    it("derives cash and security edit modes without losing imported values", () => {
      const cashDefaults = ACTIVITY_FORM_CONFIG.ADJUSTMENT.getDefaults(
        {
          activityType: ActivityType.ADJUSTMENT,
          accountId: "acc-123",
          date: new Date().toISOString(),
          amount: "0",
          currency: "USD",
          subtype: "CASH_SWEEP",
        },
        [],
      ) as AdjustmentFormValues;
      const securityDefaults = ACTIVITY_FORM_CONFIG.ADJUSTMENT.getDefaults(
        {
          activityType: ActivityType.ADJUSTMENT,
          accountId: "acc-123",
          date: new Date().toISOString(),
          assetId: "asset-option",
          assetSymbol: "AAPL260116C00200000",
          instrumentType: "OPTION",
          quantity: "1",
          unitPrice: "0",
          amount: "0",
          currency: "USD",
          subtype: ACTIVITY_SUBTYPES.OPTION_EXPIRY,
        },
        [],
      ) as AdjustmentFormValues;

      expect(cashDefaults).toMatchObject({
        adjustmentMode: "cash",
        amount: 0,
        subtype: "CASH_SWEEP",
      });
      expect(securityDefaults).toMatchObject({
        adjustmentMode: "securities",
        assetId: "AAPL260116C00200000",
        quantity: 1,
        unitPrice: 0,
        subtype: ACTIVITY_SUBTYPES.OPTION_EXPIRY,
        symbolInstrumentType: "OPTION",
      });
    });

    it("treats a cash placeholder symbol as cash even when it has an opaque asset id", () => {
      const defaults = ACTIVITY_FORM_CONFIG.ADJUSTMENT.getDefaults(
        {
          activityType: ActivityType.ADJUSTMENT,
          accountId: "acc-123",
          date: new Date().toISOString(),
          assetId: "opaque-cash-asset-id",
          assetSymbol: "$CASH-USD",
          amount: "10",
          currency: "USD",
        },
        [],
      ) as AdjustmentFormValues;

      expect(defaults).toMatchObject({
        adjustmentMode: "cash",
        amount: 10,
        assetId: null,
      });
    });

    it("clears asset fields when a security adjustment is changed to cash", () => {
      const payload = ACTIVITY_FORM_CONFIG.ADJUSTMENT.toPayload({
        adjustmentMode: "cash",
        accountId: "acc-123",
        activityDate: new Date(),
        amount: 0,
        assetId: "AAPL",
        existingAssetId: "asset-aapl",
        quantity: 2,
        unitPrice: 100,
        currency: "USD",
        quoteMode: "MARKET",
      } as AdjustmentFormValues) as Record<string, unknown>;

      expect(payload).toMatchObject({ amount: 0, quantity: null, unitPrice: null });
      expect(payload.assetId).toBeUndefined();
      expect(payload).not.toHaveProperty("existingAssetId");
    });
  });

  describe("credit form", () => {
    it("is registered as an editable desktop activity", () => {
      expect(ACTIVITY_FORM_CONFIG.CREDIT.component).toBe(CreditForm);
    });

    it("accepts a credit with a provider-supplied subtype", () => {
      const result = creditFormSchema.safeParse({
        accountId: "acc-123",
        activityDate: new Date(),
        amount: 25,
        currency: "USD",
        subtype: ACTIVITY_SUBTYPES.REBATE,
      });

      expect(result.success).toBe(true);
    });

    it("preserves the subtype in defaults and payload", () => {
      const defaults = ACTIVITY_FORM_CONFIG.CREDIT.getDefaults(
        {
          activityType: ActivityType.CREDIT,
          accountId: "acc-123",
          date: new Date().toISOString(),
          amount: "25",
          currency: "USD",
          subtype: ACTIVITY_SUBTYPES.REBATE,
        },
        [],
      ) as CreditFormValues;

      expect(defaults).toMatchObject({
        amount: 25,
        subtype: ACTIVITY_SUBTYPES.REBATE,
      });
      expect(ACTIVITY_FORM_CONFIG.CREDIT.toPayload(defaults)).toMatchObject({
        amount: 25,
        subtype: ACTIVITY_SUBTYPES.REBATE,
      });
    });
  });

  it("uses the asset-owned option multiplier in trade edit defaults", () => {
    for (const activityType of [ActivityType.BUY, ActivityType.SELL] as const) {
      const defaults = ACTIVITY_FORM_CONFIG[activityType].getDefaults(
        {
          activityType,
          accountId: "acc-123",
          date: new Date().toISOString(),
          assetSymbol: "AAPL7 260116C00200000",
          instrumentType: "OPTION",
          assetContractMultiplier: "10",
          metadata: { [METADATA_CONTRACT_MULTIPLIER]: 100 },
          amount: "61",
          currency: "USD",
        },
        [],
      ) as { contractMultiplier?: number };

      expect(defaults.contractMultiplier).toBe(10);
    }
  });

  describe("fee and tax lines", () => {
    const base = { accountId: "acc-123", activityDate: new Date(), currency: "USD" };
    const trade = { ...base, assetId: "AAPL", quantity: 10, unitPrice: 150.5, fee: 5, tax: 2 };
    const income = { ...base, symbol: "AAPL", amount: 25.5, tax: 2 };
    const lines = {
      feeLines: [{ label: "Commission", amount: 5 }],
      taxLines: [{ label: "Stamp duty", amount: 2 }],
      hadChargeLines: true,
    };

    it.each([
      ["buy", buyFormSchema, trade],
      ["sell", sellFormSchema, trade],
      ["dividend", dividendFormSchema, income],
      ["interest", interestFormSchema, income],
      ["phone", newActivitySchema, { ...trade, activityType: ActivityType.BUY }],
    ] as const)("keeps the %s form's lines for its payload", (_name, schema, values) => {
      const supportedLines = "symbol" in values ? { ...lines, feeLines: [] } : lines;
      const result = schema.safeParse({ ...values, ...supportedLines });
      expect(result.success).toBe(true);
      expect(result.data).toMatchObject(supportedLines);
    });

    it("asks for each line's label and amount", () => {
      const result = buyFormSchema.safeParse({
        ...trade,
        feeLines: [{ label: " ", amount: 5 }, { label: "Exchange fee" }],
      });
      expect(result.success).toBe(false);
      expect(result.error?.issues.map((issue) => [issue.path.join("."), issue.message])).toEqual([
        ["feeLines.0.label", "Enter a label."],
        ["feeLines.1.amount", "Enter an amount."],
      ]);
    });

    it.each([null, ""])("does not coerce an empty line amount (%s) to zero", (amount) => {
      expect(
        buyFormSchema.safeParse({
          ...trade,
          feeLines: [{ label: "Commission", amount }],
        }).success,
      ).toBe(false);
    });

    it.each([
      [buyFormSchema, trade],
      [sellFormSchema, trade],
      [newActivitySchema, { ...trade, activityType: ActivityType.BUY }],
      [newActivitySchema, { ...trade, activityType: ActivityType.INTEREST, amount: 25 }],
    ])("requires a breakdown for the other nonzero total", (schema, values) => {
      const result = schema.safeParse({ ...values, feeLines: lines.feeLines });
      expect(result.success).toBe(false);
      expect(result.error?.issues).toEqual(
        expect.arrayContaining([expect.objectContaining({ path: ["tax"] })]),
      );
    });

    it.each([buyFormSchema, sellFormSchema])(
      "rejects a line sum that loses precision",
      (schema) => {
        const result = schema.safeParse({
          ...trade,
          fee: 9007199254740992,
          tax: 0,
          feeLines: [
            { label: "a", amount: 9007199254740991 },
            { label: "b", amount: 2 },
          ],
        });
        expect(result.success).toBe(false);
        expect(result.error?.issues).toEqual(
          expect.arrayContaining([expect.objectContaining({ path: ["fee"] })]),
        );
      },
    );
  });

  describe("buyFormSchema", () => {
    it("validates a complete valid buy form", () => {
      const validData = {
        accountId: "acc-123",
        assetId: "AAPL",
        activityDate: new Date(),
        quantity: 10,
        unitPrice: 150.5,
        fee: 5,
        tax: 2,
        comment: "Test purchase",
        currency: "USD",
      };

      const result = buyFormSchema.safeParse(validData);
      expect(result.success).toBe(true);
    });

    it("fails when tax is negative", () => {
      const result = buyFormSchema.safeParse({
        accountId: "acc-123",
        assetId: "AAPL",
        activityDate: new Date(),
        quantity: 10,
        unitPrice: 150.5,
        fee: 5,
        tax: -1,
        currency: "USD",
      });

      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues.map((issue) => issue.message)).toContain(
          "Tax must be non-negative.",
        );
      }
    });

    it("fails when accountId is empty", () => {
      const invalidData = {
        accountId: "",
        assetId: "AAPL",
        activityDate: new Date(),
        quantity: 10,
        unitPrice: 150.5,
        currency: "USD",
      };

      const result = buyFormSchema.safeParse(invalidData);
      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues[0].message).toBe("Please select an account.");
      }
    });

    it("fails when assetId is empty", () => {
      const invalidData = {
        accountId: "acc-123",
        assetId: "",
        activityDate: new Date(),
        quantity: 10,
        unitPrice: 150.5,
        currency: "USD",
      };

      const result = buyFormSchema.safeParse(invalidData);
      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues[0].message).toBe("Please enter a symbol.");
      }
    });

    it("fails when quantity is zero or negative", () => {
      const zeroQuantity = {
        accountId: "acc-123",
        assetId: "AAPL",
        activityDate: new Date(),
        quantity: 0,
        unitPrice: 150.5,
        currency: "USD",
      };

      const result = buyFormSchema.safeParse(zeroQuantity);
      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues[0].message).toBe("Quantity must be greater than 0.");
      }

      const negativeQuantity = {
        ...zeroQuantity,
        quantity: -5,
      };

      const negativeResult = buyFormSchema.safeParse(negativeQuantity);
      expect(negativeResult.success).toBe(false);
    });

    it("fails when unitPrice is zero or negative", () => {
      const zeroPrice = {
        accountId: "acc-123",
        assetId: "AAPL",
        activityDate: new Date(),
        quantity: 10,
        unitPrice: 0,
        currency: "USD",
      };

      const result = buyFormSchema.safeParse(zeroPrice);
      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues[0].message).toBe("Price must be greater than 0.");
      }
    });

    it("fails when fee is negative", () => {
      const negativeFee = {
        accountId: "acc-123",
        assetId: "AAPL",
        activityDate: new Date(),
        quantity: 10,
        unitPrice: 150.5,
        fee: -5,
        currency: "USD",
      };

      const result = buyFormSchema.safeParse(negativeFee);
      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues[0].message).toBe("Fee must be non-negative.");
      }
    });

    it("coerces string numbers to numbers", () => {
      const stringNumbers = {
        accountId: "acc-123",
        assetId: "AAPL",
        activityDate: new Date(),
        quantity: "10" as unknown as number,
        unitPrice: "150.5" as unknown as number,
        fee: "5" as unknown as number,
        currency: "USD",
      };

      const result = buyFormSchema.safeParse(stringNumbers);
      expect(result.success).toBe(true);
      if (result.success) {
        expect(typeof result.data.quantity).toBe("number");
        expect(typeof result.data.unitPrice).toBe("number");
        expect(typeof result.data.fee).toBe("number");
      }
    });
  });

  describe("sellFormSchema", () => {
    it("validates a complete valid sell form", () => {
      const validData = {
        accountId: "acc-123",
        assetId: "AAPL",
        activityDate: new Date(),
        quantity: 10,
        unitPrice: 150.5,
        fee: 5,
        tax: 2,
        comment: "Test sale",
        currency: "USD",
      };

      const result = sellFormSchema.safeParse(validData);
      expect(result.success).toBe(true);
    });

    it("fails when tax is negative", () => {
      const result = sellFormSchema.safeParse({
        accountId: "acc-123",
        assetId: "AAPL",
        activityDate: new Date(),
        quantity: 10,
        unitPrice: 150.5,
        fee: 5,
        tax: -1,
        currency: "USD",
      });

      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues.map((issue) => issue.message)).toContain(
          "Tax must be non-negative.",
        );
      }
    });

    it("fails when required fields are missing", () => {
      const missingFields = {
        accountId: "",
        assetId: "",
      };

      const result = sellFormSchema.safeParse(missingFields);
      expect(result.success).toBe(false);
    });

    it("fails when quantity is not positive", () => {
      const invalidQuantity = {
        accountId: "acc-123",
        assetId: "AAPL",
        activityDate: new Date(),
        quantity: 0,
        unitPrice: 150.5,
        currency: "USD",
      };

      const result = sellFormSchema.safeParse(invalidQuantity);
      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues[0].message).toBe("Quantity must be greater than 0.");
      }
    });
  });

  describe("depositFormSchema", () => {
    it("validates a complete valid deposit form", () => {
      const validData = {
        accountId: "acc-123",
        activityDate: new Date(),
        amount: 1000,
        comment: "Monthly deposit",
        currency: "USD",
      };

      const result = depositFormSchema.safeParse(validData);
      expect(result.success).toBe(true);
    });

    it("fails when accountId is empty", () => {
      const invalidData = {
        accountId: "",
        activityDate: new Date(),
        amount: 1000,
        currency: "USD",
      };

      const result = depositFormSchema.safeParse(invalidData);
      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues[0].message).toBe("Please select an account.");
      }
    });

    it("accepts an explicit zero amount", () => {
      const zeroAmount = {
        accountId: "acc-123",
        activityDate: new Date(),
        amount: 0,
        currency: "USD",
      };

      const result = depositFormSchema.safeParse(zeroAmount);
      expect(result.success).toBe(true);
    });

    it("allows optional comment to be null", () => {
      const withNullComment = {
        accountId: "acc-123",
        activityDate: new Date(),
        amount: 1000,
        comment: null,
        currency: "USD",
      };

      const result = depositFormSchema.safeParse(withNullComment);
      expect(result.success).toBe(true);
    });
  });

  describe("withdrawalFormSchema", () => {
    it("validates a complete valid withdrawal form", () => {
      const validData = {
        accountId: "acc-123",
        activityDate: new Date(),
        amount: 500,
        comment: "Emergency withdrawal",
        currency: "USD",
      };

      const result = withdrawalFormSchema.safeParse(validData);
      expect(result.success).toBe(true);
    });

    it("fails when amount is not positive", () => {
      const invalidAmount = {
        accountId: "acc-123",
        activityDate: new Date(),
        amount: -100,
        currency: "USD",
      };

      const result = withdrawalFormSchema.safeParse(invalidAmount);
      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues[0].message).toBe("Amount must be non-negative.");
      }
    });
  });

  describe("dividendFormSchema", () => {
    it("validates a complete valid dividend form", () => {
      const validData = {
        accountId: "acc-123",
        symbol: "AAPL",
        activityDate: new Date(),
        amount: 25.5,
        comment: "Q1 dividend",
        currency: "USD",
      };

      const result = dividendFormSchema.safeParse(validData);
      expect(result.success).toBe(true);
    });

    it("fails when symbol is empty", () => {
      const invalidData = {
        accountId: "acc-123",
        symbol: "",
        activityDate: new Date(),
        amount: 25.5,
        currency: "USD",
      };

      const result = dividendFormSchema.safeParse(invalidData);
      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues[0].message).toBe("Please enter a symbol.");
      }
    });

    it("accepts an explicit zero amount", () => {
      const zeroAmount = {
        accountId: "acc-123",
        symbol: "AAPL",
        activityDate: new Date(),
        amount: 0,
        currency: "USD",
      };

      const result = dividendFormSchema.safeParse(zeroAmount);
      expect(result.success).toBe(true);
    });

    it("accepts a cash dividend edit with stored quantity/unitPrice of 0", () => {
      // Regression: cash records persist quantity=0/unitPrice=0; editing them
      // must not fail validation on these hidden fields.
      const result = dividendFormSchema.safeParse({
        accountId: "acc-123",
        symbol: "AAPL",
        activityDate: new Date(),
        amount: 25.5,
        quantity: 0,
        unitPrice: 0,
        subtype: null,
        currency: "USD",
      });

      expect(result.success).toBe(true);
    });

    it("requires a positive quantity for asset-backed dividends", () => {
      const base = {
        accountId: "acc-123",
        symbol: "AAPL",
        activityDate: new Date(),
        amount: 25.5,
        unitPrice: 150,
        subtype: ACTIVITY_SUBTYPES.DRIP,
        currency: "USD",
      };

      const zeroQuantity = dividendFormSchema.safeParse({ ...base, quantity: 0 });
      expect(zeroQuantity.success).toBe(false);
      if (!zeroQuantity.success) {
        expect(zeroQuantity.error.issues.map((issue) => issue.message)).toContain(
          "Received quantity is required.",
        );
      }

      const negativeQuantity = dividendFormSchema.safeParse({ ...base, quantity: -1 });
      expect(negativeQuantity.success).toBe(false);
      if (!negativeQuantity.success) {
        expect(negativeQuantity.error.issues.map((issue) => issue.message)).toContain(
          "Received quantity must be greater than 0.",
        );
      }
    });

    it("rejects a negative FMV per unit for asset-backed dividends", () => {
      const result = dividendFormSchema.safeParse({
        accountId: "acc-123",
        symbol: "AAPL",
        activityDate: new Date(),
        amount: 25.5,
        quantity: 2,
        unitPrice: -150,
        subtype: ACTIVITY_SUBTYPES.DRIP,
        currency: "USD",
      });

      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues.map((issue) => issue.message)).toContain(
          "FMV per unit must be greater than 0.",
        );
      }
    });
  });

  describe("transferFormSchema", () => {
    describe("internal cash transfers", () => {
      it("validates a complete valid internal cash transfer", () => {
        const validData = {
          isExternal: false,
          direction: "in",
          fromAccountId: "acc-123",
          toAccountId: "acc-456",
          activityDate: new Date(),
          transferMode: "cash",
          amount: 1000,
          comment: "Transfer to savings",
          currency: "USD",
          sourceCurrency: "HKD",
          destinationCurrency: "HKD",
        };

        const result = transferFormSchema.safeParse(validData);
        expect(result.success).toBe(true);
      });

      it.each(["sourceCurrency", "destinationCurrency"] as const)(
        "requires %s for internal cash transfers",
        (field) => {
          for (const currency of [undefined, "", "   "]) {
            const result = transferFormSchema.safeParse({
              fromAccountId: "acc-123",
              toAccountId: "acc-456",
              activityDate: new Date(),
              transferMode: "cash",
              sourceAmount: 1000,
              currency: "HKD",
              sourceCurrency: "HKD",
              destinationCurrency: "HKD",
              [field]: currency,
            });
            expect(result.success).toBe(false);
            if (!result.success) {
              expect(result.error.issues).toEqual(
                expect.arrayContaining([expect.objectContaining({ path: [field] })]),
              );
            }
          }
        },
      );

      it("fails when fromAccountId is empty for internal transfer", () => {
        const invalidData = {
          isExternal: false,
          fromAccountId: "",
          toAccountId: "acc-456",
          activityDate: new Date(),
          transferMode: "cash",
          amount: 1000,
          currency: "USD",
        };

        const result = transferFormSchema.safeParse(invalidData);
        expect(result.success).toBe(false);
        if (!result.success) {
          const error = result.error.issues.find((issue) =>
            issue.message.includes("source account"),
          );
          expect(error).toBeDefined();
        }
      });

      it("fails when toAccountId is empty for internal transfer", () => {
        const invalidData = {
          isExternal: false,
          fromAccountId: "acc-123",
          toAccountId: "",
          activityDate: new Date(),
          transferMode: "cash",
          amount: 1000,
          currency: "USD",
        };

        const result = transferFormSchema.safeParse(invalidData);
        expect(result.success).toBe(false);
        if (!result.success) {
          const error = result.error.issues.find((issue) =>
            issue.message.includes("destination account"),
          );
          expect(error).toBeDefined();
        }
      });

      it("fails when source and destination accounts and currencies are the same", () => {
        const sameAccount = {
          isExternal: false,
          fromAccountId: "acc-123",
          toAccountId: "acc-123",
          activityDate: new Date(),
          transferMode: "cash",
          amount: 1000,
          currency: "USD",
          sourceCurrency: "USD",
          destinationCurrency: "USD",
        };

        const result = transferFormSchema.safeParse(sameAccount);
        expect(result.success).toBe(false);
        if (!result.success) {
          const refinementError = result.error.issues.find(
            (issue) =>
              issue.path.includes("destinationCurrency") && issue.message.includes("different"),
          );
          expect(refinementError).toBeDefined();
        }
      });

      it("fails when amount is not positive in cash mode", () => {
        const invalidAmount = {
          isExternal: false,
          fromAccountId: "acc-123",
          toAccountId: "acc-456",
          activityDate: new Date(),
          transferMode: "cash",
          amount: 0,
          currency: "USD",
        };

        const result = transferFormSchema.safeParse(invalidAmount);
        expect(result.success).toBe(false);
        if (!result.success) {
          const error = result.error.issues.find((issue) =>
            issue.message.includes("enter an amount"),
          );
          expect(error).toBeDefined();
        }
      });
    });

    describe("internal securities transfers", () => {
      it("validates a complete valid internal securities transfer", () => {
        const validData = {
          isExternal: false,
          fromAccountId: "acc-123",
          toAccountId: "acc-456",
          activityDate: new Date(),
          transferMode: "securities",
          assetId: "AAPL",
          quantity: 10,
          comment: "Security transfer",
          currency: "USD",
        };

        const result = transferFormSchema.safeParse(validData);
        expect(result.success).toBe(true);
      });

      it("fails when assetId is missing in securities mode", () => {
        const invalidData = {
          isExternal: false,
          fromAccountId: "acc-123",
          toAccountId: "acc-456",
          activityDate: new Date(),
          transferMode: "securities",
          quantity: 10,
          currency: "USD",
        };

        const result = transferFormSchema.safeParse(invalidData);
        expect(result.success).toBe(false);
        if (!result.success) {
          const error = result.error.issues.find((issue) =>
            issue.message.includes("select a symbol"),
          );
          expect(error).toBeDefined();
        }
      });

      it("fails when quantity is missing in securities mode", () => {
        const invalidData = {
          isExternal: false,
          fromAccountId: "acc-123",
          toAccountId: "acc-456",
          activityDate: new Date(),
          transferMode: "securities",
          assetId: "AAPL",
          currency: "USD",
        };

        const result = transferFormSchema.safeParse(invalidData);
        expect(result.success).toBe(false);
        if (!result.success) {
          const error = result.error.issues.find((issue) =>
            issue.message.includes("enter a quantity"),
          );
          expect(error).toBeDefined();
        }
      });

      it("fails when quantity is zero or negative in securities mode", () => {
        const invalidQuantity = {
          isExternal: false,
          fromAccountId: "acc-123",
          toAccountId: "acc-456",
          activityDate: new Date(),
          transferMode: "securities",
          assetId: "AAPL",
          quantity: 0,
          currency: "USD",
        };

        const result = transferFormSchema.safeParse(invalidQuantity);
        expect(result.success).toBe(false);
        if (!result.success) {
          const quantityError = result.error.issues.find((issue) =>
            issue.message.includes("enter a quantity"),
          );
          expect(quantityError).toBeDefined();
        }
      });
    });

    describe("external transfers", () => {
      it("validates a complete valid external transfer in (cash)", () => {
        const validData = {
          isExternal: true,
          direction: "in",
          accountId: "acc-123",
          activityDate: new Date(),
          transferMode: "cash",
          amount: 2000,
          comment: "External transfer in",
          currency: "USD",
        };

        const result = transferFormSchema.safeParse(validData);
        expect(result.success).toBe(true);
      });

      it("validates a complete valid external transfer out (cash)", () => {
        const validData = {
          isExternal: true,
          direction: "out",
          accountId: "acc-123",
          activityDate: new Date(),
          transferMode: "cash",
          amount: 500,
          comment: "External transfer out",
          currency: "USD",
        };

        const result = transferFormSchema.safeParse(validData);
        expect(result.success).toBe(true);
      });

      it("fails when accountId is empty for external transfer", () => {
        const invalidData = {
          isExternal: true,
          direction: "in",
          accountId: "",
          activityDate: new Date(),
          transferMode: "cash",
          amount: 1000,
          currency: "USD",
        };

        const result = transferFormSchema.safeParse(invalidData);
        expect(result.success).toBe(false);
        if (!result.success) {
          const error = result.error.issues.find((issue) =>
            issue.message.includes("select an account"),
          );
          expect(error).toBeDefined();
        }
      });

      it("validates external securities transfer", () => {
        const validData = {
          isExternal: true,
          direction: "in",
          accountId: "acc-123",
          activityDate: new Date(),
          transferMode: "securities",
          assetId: "AAPL",
          quantity: 5,
          unitPrice: 100,
          comment: "External securities transfer in",
          currency: "USD",
        };

        const result = transferFormSchema.safeParse(validData);
        expect(result.success).toBe(true);
      });
    });
  });

  describe("splitFormSchema", () => {
    it("validates a complete valid split form", () => {
      const validData = {
        accountId: "acc-123",
        symbol: "AAPL",
        activityDate: new Date(),
        splitRatio: 2,
        comment: "2:1 stock split",
        currency: "USD",
      };

      const result = splitFormSchema.safeParse(validData);
      expect(result.success).toBe(true);
    });

    it("fails when symbol is empty", () => {
      const invalidData = {
        accountId: "acc-123",
        symbol: "",
        activityDate: new Date(),
        splitRatio: 2,
        currency: "USD",
      };

      const result = splitFormSchema.safeParse(invalidData);
      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues[0].message).toBe("Please enter a symbol.");
      }
    });

    it("fails when splitRatio is zero or negative", () => {
      const zeroRatio = {
        accountId: "acc-123",
        symbol: "AAPL",
        activityDate: new Date(),
        splitRatio: 0,
        currency: "USD",
      };

      const result = splitFormSchema.safeParse(zeroRatio);
      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues[0].message).toBe("Split ratio must be greater than 0.");
      }
    });

    it("accepts decimal split ratios", () => {
      const decimalRatio = {
        accountId: "acc-123",
        symbol: "AAPL",
        activityDate: new Date(),
        splitRatio: 0.5, // Reverse split
        currency: "USD",
      };

      const result = splitFormSchema.safeParse(decimalRatio);
      expect(result.success).toBe(true);
    });
  });

  describe("feeFormSchema", () => {
    it("validates a complete valid fee form", () => {
      const validData = {
        accountId: "acc-123",
        activityDate: new Date(),
        amount: 25,
        comment: "Account maintenance fee",
        currency: "USD",
      };

      const result = feeFormSchema.safeParse(validData);
      expect(result.success).toBe(true);
    });

    it("accepts an explicit zero amount", () => {
      const zeroAmount = {
        accountId: "acc-123",
        activityDate: new Date(),
        amount: 0,
        currency: "USD",
      };

      const result = feeFormSchema.safeParse(zeroAmount);
      expect(result.success).toBe(true);
    });
  });

  describe("interestFormSchema", () => {
    it("validates a complete valid interest form", () => {
      const validData = {
        accountId: "acc-123",
        activityDate: new Date(),
        amount: 15.5,
        tax: 1.25,
        comment: "Monthly interest",
        currency: "USD",
      };

      const result = interestFormSchema.safeParse(validData);
      expect(result.success).toBe(true);
      if (result.success) {
        expect(result.data.tax).toBe(1.25);
      }
    });

    it("fails when amount is not positive", () => {
      const invalidAmount = {
        accountId: "acc-123",
        activityDate: new Date(),
        amount: -5,
        currency: "USD",
      };

      const result = interestFormSchema.safeParse(invalidAmount);
      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues[0].message).toBe("Amount must be non-negative.");
      }
    });

    it("fails when withholding tax is negative", () => {
      const result = interestFormSchema.safeParse({
        accountId: "acc-123",
        activityDate: new Date(),
        amount: 15.5,
        tax: -0.01,
        currency: "USD",
      });

      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues.map((issue) => issue.message)).toContain(
          "Withholding tax must be non-negative.",
        );
      }
    });

    it("accepts a cash interest edit with stored quantity/unitPrice of 0", () => {
      // Regression: cash records persist quantity=0/unitPrice=0; editing them
      // must not fail validation on these hidden fields.
      const result = interestFormSchema.safeParse({
        accountId: "acc-123",
        activityDate: new Date(),
        amount: 15.5,
        quantity: 0,
        unitPrice: 0,
        subtype: null,
        currency: "USD",
      });

      expect(result.success).toBe(true);
    });

    it("requires a positive quantity for staking rewards", () => {
      const base = {
        accountId: "acc-123",
        symbol: "BTC",
        activityDate: new Date(),
        amount: 15.5,
        unitPrice: 100,
        subtype: ACTIVITY_SUBTYPES.STAKING_REWARD,
        currency: "USD",
      };

      const zeroQuantity = interestFormSchema.safeParse({ ...base, quantity: 0 });
      expect(zeroQuantity.success).toBe(false);
      if (!zeroQuantity.success) {
        expect(zeroQuantity.error.issues.map((issue) => issue.message)).toContain(
          "Received quantity is required.",
        );
      }

      const negativeQuantity = interestFormSchema.safeParse({ ...base, quantity: -0.5 });
      expect(negativeQuantity.success).toBe(false);
      if (!negativeQuantity.success) {
        expect(negativeQuantity.error.issues.map((issue) => issue.message)).toContain(
          "Received quantity must be greater than 0.",
        );
      }
    });

    it("rejects a negative FMV per unit for staking rewards", () => {
      const result = interestFormSchema.safeParse({
        accountId: "acc-123",
        symbol: "BTC",
        activityDate: new Date(),
        amount: 15.5,
        quantity: 0.5,
        unitPrice: -100,
        subtype: ACTIVITY_SUBTYPES.STAKING_REWARD,
        currency: "USD",
      });

      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues.map((issue) => issue.message)).toContain(
          "FMV per unit must be greater than 0.",
        );
      }
    });
  });

  describe("taxFormSchema", () => {
    it("validates a complete valid tax form", () => {
      const validData = {
        accountId: "acc-123",
        activityDate: new Date(),
        amount: 100,
        comment: "Withholding tax",
        currency: "USD",
      };

      const result = taxFormSchema.safeParse(validData);
      expect(result.success).toBe(true);
    });

    it("accepts an explicit zero amount", () => {
      const zeroAmount = {
        accountId: "acc-123",
        activityDate: new Date(),
        amount: 0,
        currency: "USD",
      };

      const result = taxFormSchema.safeParse(zeroAmount);
      expect(result.success).toBe(true);
    });

    it("fails when accountId is missing", () => {
      const missingAccount = {
        accountId: "",
        activityDate: new Date(),
        amount: 100,
        currency: "USD",
      };

      const result = taxFormSchema.safeParse(missingAccount);
      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues[0].message).toBe("Please select an account.");
      }
    });
  });

  describe("buyFormSchema option validation", () => {
    it("fails when option fields are missing for assetType=option", () => {
      const data = {
        assetType: "option",
        accountId: "acc-123",
        activityDate: new Date(),
        quantity: 1,
        unitPrice: 5.0,
        fee: 0,
        currency: "USD",
      };

      const result = buyFormSchema.safeParse(data);
      expect(result.success).toBe(false);
      if (!result.success) {
        const paths = result.error.issues.map((i) => i.path[0]);
        expect(paths).toContain("underlyingSymbol");
        expect(paths).toContain("strikePrice");
        expect(paths).toContain("expirationDate");
      }
    });

    it("requires an explicit Open/Close position intent for options", () => {
      const data = {
        assetType: "option",
        accountId: "acc-123",
        activityDate: new Date(),
        quantity: 1,
        unitPrice: 5.0,
        fee: 0,
        currency: "USD",
        underlyingSymbol: "AAPL",
        strikePrice: 150,
        expirationDate: "2025-01-17",
        optionType: "CALL",
        contractMultiplier: 100,
        // no subtype chosen
      };

      const result = buyFormSchema.safeParse(data);
      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues.map((i) => i.path[0])).toContain("subtype");
      }
    });

    it("passes when all option fields and an intent are provided", () => {
      const data = {
        assetType: "option",
        accountId: "acc-123",
        activityDate: new Date(),
        quantity: 1,
        unitPrice: 5.0,
        fee: 0,
        currency: "USD",
        underlyingSymbol: "AAPL",
        strikePrice: 150,
        expirationDate: "2025-01-17",
        optionType: "CALL",
        contractMultiplier: 100,
        subtype: ACTIVITY_SUBTYPES.POSITION_OPEN,
      };

      const result = buyFormSchema.safeParse(data);
      expect(result.success).toBe(true);
    });
  });

  describe("transferFormSchema external securities cost basis", () => {
    it("fails when unitPrice is missing for external securities transfer-in", () => {
      const data = {
        isExternal: true,
        direction: "in",
        accountId: "acc-123",
        activityDate: new Date(),
        transferMode: "securities",
        assetId: "AAPL",
        quantity: 10,
        currency: "USD",
      };

      const result = transferFormSchema.safeParse(data);
      expect(result.success).toBe(false);
      if (!result.success) {
        const error = result.error.issues.find((i) => i.message.includes("cost basis"));
        expect(error).toBeDefined();
      }
    });

    it("does not require unitPrice for external securities transfer-out", () => {
      const data = {
        isExternal: true,
        direction: "out",
        accountId: "acc-123",
        activityDate: new Date(),
        transferMode: "securities",
        assetId: "AAPL",
        quantity: 10,
        currency: "USD",
      };

      const result = transferFormSchema.safeParse(data);
      expect(result.success).toBe(true);
    });
  });

  describe("TRANSFER toPayload", () => {
    it("initializes cash transfers as cash even when they have a generated cash asset id", () => {
      const defaults = ACTIVITY_FORM_CONFIG.TRANSFER.getDefaults(
        {
          activityType: ActivityType.TRANSFER_IN,
          accountId: "acc-123",
          date: new Date().toISOString(),
          amount: "1000",
          currency: "USD",
          assetId: "CASH:USD",
          assetSymbol: "CASH",
        },
        [],
      ) as any;

      expect(defaults.transferMode).toBe("cash");
      expect(defaults.assetId).toBeNull();
    });

    it("does not infer external mode for unpaired existing transfers", () => {
      const defaults = ACTIVITY_FORM_CONFIG.TRANSFER.getDefaults(
        {
          id: "transfer-in-1",
          activityType: ActivityType.TRANSFER_IN,
          accountId: "acc-123",
          date: new Date().toISOString(),
          amount: "1000",
          currency: "USD",
        },
        [],
      ) as any;

      expect(defaults.isExternal).toBe(false);
      expect(defaults.accountId).toBe("");
      expect(defaults.toAccountId).toBe("acc-123");
    });

    it("uses persisted external metadata for existing transfers", () => {
      const defaults = ACTIVITY_FORM_CONFIG.TRANSFER.getDefaults(
        {
          id: "transfer-in-1",
          activityType: ActivityType.TRANSFER_IN,
          accountId: "acc-123",
          date: new Date().toISOString(),
          amount: "1000",
          currency: "USD",
          metadata: { flow: { is_external: true } },
        },
        [],
      ) as any;

      expect(defaults.isExternal).toBe(true);
      expect(defaults.accountId).toBe("acc-123");
      expect(defaults.toAccountId).toBe("");
    });

    it("includes unitPrice in payload for external securities transfer-in", () => {
      const formData = {
        isExternal: true,
        direction: "in" as const,
        accountId: "acc-123",
        activityDate: new Date(),
        transferMode: "securities" as const,
        assetId: "AAPL",
        quantity: 10,
        unitPrice: 150.5,
        currency: "USD",
      };

      const payload = ACTIVITY_FORM_CONFIG.TRANSFER.toPayload(formData as any);
      expect(payload).toHaveProperty("unitPrice", 150.5);
    });

    it("omits selected existing asset id when securities symbol is cleared", () => {
      const formData = {
        isExternal: false,
        fromAccountId: "acc-123",
        toAccountId: "acc-456",
        activityDate: new Date(),
        transferMode: "cash" as const,
        amount: 1000,
        assetId: null,
        existingAssetId: "asset-stale",
        currency: "USD",
      };

      const payload = ACTIVITY_FORM_CONFIG.TRANSFER.toPayload(formData as any);
      expect(payload).not.toHaveProperty("existingAssetId");
    });

    it("omits unitPrice when not provided", () => {
      const formData = {
        isExternal: false,
        fromAccountId: "acc-123",
        activityDate: new Date(),
        transferMode: "cash" as const,
        amount: 1000,
        currency: "USD",
      };

      const payload = ACTIVITY_FORM_CONFIG.TRANSFER.toPayload(formData as any) as any;
      expect(payload.unitPrice).toBeUndefined();
    });
  });

  describe("income toPayload", () => {
    it("clears stale asset-backed dividend values when switching back to cash", () => {
      const formData = {
        accountId: "acc-123",
        activityDate: new Date(),
        symbol: "AAPL",
        amount: 12,
        tax: 1.8,
        quantity: 2,
        unitPrice: 6,
        subtype: null,
        currency: "USD",
      } satisfies DividendFormValues;

      const payload = ACTIVITY_FORM_CONFIG.DIVIDEND.toPayload(formData);

      expect(payload).toMatchObject({ subtype: null, quantity: null, unitPrice: null, tax: 1.8 });
    });

    it("keeps asset-backed values for dividend in kind", () => {
      const formData = {
        accountId: "acc-123",
        activityDate: new Date(),
        symbol: "AAPL",
        amount: 12,
        tax: 1.8,
        quantity: 2,
        unitPrice: 6,
        subtype: ACTIVITY_SUBTYPES.DIVIDEND_IN_KIND,
        currency: "USD",
      } satisfies DividendFormValues;

      const payload = ACTIVITY_FORM_CONFIG.DIVIDEND.toPayload(formData);

      expect(payload).toMatchObject({
        subtype: ACTIVITY_SUBTYPES.DIVIDEND_IN_KIND,
        quantity: 2,
        unitPrice: 6,
        tax: 1.8,
      });
    });

    it("keeps an exact provider symbol selected for a dividend asset", () => {
      const formData = {
        accountId: "acc-123",
        activityDate: new Date(),
        symbol: "ABC",
        amount: 12,
        tax: 0,
        subtype: null,
        currency: "USD",
        exchangeMic: "XNAS",
        symbolQuoteCcy: "USD",
        symbolInstrumentType: "EQUITY",
        assetMetadata: {
          providerId: "YAHOO",
          providerSymbol: "ABC.ZZ",
        },
      } satisfies DividendFormValues;

      const payload = ACTIVITY_FORM_CONFIG.DIVIDEND.toPayload(formData);

      expect(payload).toMatchObject({
        assetId: "ABC",
        exchangeMic: "XNAS",
        assetMetadata: {
          providerId: "YAHOO",
          providerSymbol: "ABC.ZZ",
        },
      });
    });

    it("clears stale staking values when switching interest back to cash", () => {
      const formData = {
        accountId: "acc-123",
        activityDate: new Date(),
        symbol: "ETH",
        amount: 12,
        tax: 1.8,
        quantity: 2,
        unitPrice: 6,
        subtype: null,
        currency: "USD",
      } satisfies InterestFormValues;

      const payload = ACTIVITY_FORM_CONFIG.INTEREST.toPayload(formData);

      expect(payload).toMatchObject({ subtype: null, quantity: null, unitPrice: null, tax: 1.8 });
    });

    it("keeps asset-backed values for staking rewards", () => {
      const formData = {
        accountId: "acc-123",
        activityDate: new Date(),
        symbol: "ETH",
        amount: 12,
        tax: 1.8,
        quantity: 2,
        unitPrice: 6,
        subtype: ACTIVITY_SUBTYPES.STAKING_REWARD,
        currency: "USD",
      } satisfies InterestFormValues;

      const payload = ACTIVITY_FORM_CONFIG.INTEREST.toPayload(formData);

      expect(payload).toMatchObject({
        subtype: ACTIVITY_SUBTYPES.STAKING_REWARD,
        quantity: 2,
        unitPrice: 6,
        tax: 1.8,
      });
    });
  });

  describe("standalone charge (FEE/TAX) defaults and payload", () => {
    it("FEE getDefaults surfaces the fee field as the editable amount (fee → amount)", () => {
      const defaults = ACTIVITY_FORM_CONFIG.FEE.getDefaults(
        {
          activityType: ActivityType.FEE,
          accountId: "acc-123",
          date: new Date().toISOString(),
          fee: "10",
          amount: "0",
          currency: "USD",
        },
        [],
      ) as any;

      expect(defaults.amount).toBe(10);
    });

    it("FEE getDefaults falls back to amount when fee is absent", () => {
      const defaults = ACTIVITY_FORM_CONFIG.FEE.getDefaults(
        {
          activityType: ActivityType.FEE,
          accountId: "acc-123",
          date: new Date().toISOString(),
          fee: "0",
          amount: "25",
          currency: "USD",
        },
        [],
      ) as any;

      expect(defaults.amount).toBe(25);
    });

    it("FEE toPayload resets legacy fee to zero so amount is booked", () => {
      const payload = ACTIVITY_FORM_CONFIG.FEE.toPayload({
        accountId: "acc-123",
        activityDate: new Date(),
        amount: 20,
        comment: null,
        subtype: null,
        currency: "USD",
      } as any) as any;

      expect(payload).toMatchObject({ amount: 20, fee: 0 });
    });

    it("TAX getDefaults surfaces the tax field as the editable amount (tax → fee → amount)", () => {
      const defaults = ACTIVITY_FORM_CONFIG.TAX.getDefaults(
        {
          activityType: ActivityType.TAX,
          accountId: "acc-123",
          date: new Date().toISOString(),
          tax: "15",
          fee: "0",
          amount: "0",
          currency: "USD",
        },
        [],
      ) as any;

      expect(defaults.amount).toBe(15);
    });

    it("TAX getDefaults falls back to fee, then amount", () => {
      const withFee = ACTIVITY_FORM_CONFIG.TAX.getDefaults(
        {
          activityType: ActivityType.TAX,
          accountId: "acc-123",
          date: new Date().toISOString(),
          tax: "0",
          fee: "10",
          amount: "25",
          currency: "USD",
        },
        [],
      ) as any;
      expect(withFee.amount).toBe(10);

      const withAmount = ACTIVITY_FORM_CONFIG.TAX.getDefaults(
        {
          activityType: ActivityType.TAX,
          accountId: "acc-123",
          date: new Date().toISOString(),
          tax: "0",
          fee: "0",
          amount: "25",
          currency: "USD",
        },
        [],
      ) as any;
      expect(withAmount.amount).toBe(25);
    });

    it("TAX toPayload resets legacy tax and fee to zero so amount is booked", () => {
      const payload = ACTIVITY_FORM_CONFIG.TAX.toPayload({
        accountId: "acc-123",
        activityDate: new Date(),
        amount: 20,
        comment: null,
        subtype: null,
        currency: "USD",
      } as any) as any;

      expect(payload).toMatchObject({ amount: 20, fee: 0, tax: 0 });
    });
  });

  describe("asset identity payloads", () => {
    it("omits stale selected asset id for option payloads", () => {
      const payload = ACTIVITY_FORM_CONFIG.BUY.toPayload({
        accountId: "acc-123",
        activityDate: new Date(),
        assetId: "AAPL260116C00250000",
        existingAssetId: "asset-aapl-stock",
        symbolInstrumentType: "OPTION",
        quantity: 1,
        unitPrice: 10,
        fee: 0,
        currency: "USD",
      } as any);

      expect(payload).not.toHaveProperty("existingAssetId");
    });
  });

  describe("newActivitySchema empty charges", () => {
    it("saves an empty fee or tax as 0", () => {
      const charges = { DEPOSIT: ["fee"], DIVIDEND: ["fee", "tax"], INTEREST: ["fee", "tax"] };
      for (const [activityType, fields] of Object.entries(charges)) {
        const result = newActivitySchema.safeParse({
          accountId: "acc-123",
          activityType,
          activityDate: new Date(),
          amount: 10,
          currency: "USD",
          fee: undefined,
          tax: undefined,
        });

        expect(result.success).toBe(true);
        for (const field of fields) {
          expect(result.data).toHaveProperty(field, 0);
        }
      }
    });
  });

  describe("newActivitySchema extended mobile edit types", () => {
    it("accepts explicit zero cash and income amounts", () => {
      for (const activityType of ["DEPOSIT", "WITHDRAWAL", "DIVIDEND", "INTEREST", "CREDIT"]) {
        const result = newActivitySchema.safeParse({
          accountId: "acc-123",
          activityType,
          activityDate: new Date(),
          amount: 0,
          currency: "USD",
        });

        expect(result.success).toBe(true);
      }
    });

    it("accepts activity date strings with or without seconds", () => {
      for (const activityDate of ["2024-03-04T12:00Z", "2024-03-04T12:00:00.000Z"]) {
        const result = newActivitySchema.safeParse({
          accountId: "acc-123",
          activityType: "DEPOSIT",
          activityDate,
          amount: 10,
          currency: "USD",
        });

        expect(result.success).toBe(true);
      }
    });

    it("accepts credit activities", () => {
      const result = newActivitySchema.safeParse({
        accountId: "acc-123",
        activityType: "CREDIT",
        activityDate: new Date(),
        amount: 25,
        currency: "USD",
        exchangeMic: null,
      });

      expect(result.success).toBe(true);
    });

    it("accepts cash interest after asset-backed fields are cleared", () => {
      const result = newActivitySchema.safeParse({
        accountId: "acc-123",
        activityType: "INTEREST",
        activityDate: new Date(),
        subtype: null,
        amount: 25,
        quantity: undefined,
        unitPrice: undefined,
        currency: "USD",
        exchangeMic: null,
      });

      expect(result.success).toBe(true);
    });

    it("accepts cash dividend/interest edits with stored quantity/unitPrice of 0", () => {
      // Regression: cash records persist quantity=0/unitPrice=0 (delivered as
      // truthy "0" strings), so mobile edit defaults feed 0 into the form.
      // Validation must not reject these hidden fields.
      for (const activityType of ["DIVIDEND", "INTEREST"]) {
        const result = newActivitySchema.safeParse({
          accountId: "acc-123",
          activityType,
          activityDate: new Date(),
          subtype: null,
          amount: 25,
          quantity: 0,
          unitPrice: 0,
          currency: "USD",
          exchangeMic: null,
        });

        expect(result.success).toBe(true);
      }
    });

    it("strips stale tax values from transfer activities", () => {
      const result = newActivitySchema.safeParse({
        accountId: "acc-123",
        activityType: "TRANSFER_OUT",
        activityDate: new Date(),
        transferMode: "cash",
        direction: "out",
        amount: 25,
        tax: 1.25,
        currency: "USD",
      });

      expect(result.success).toBe(true);
      if (result.success) {
        expect("tax" in result.data).toBe(false);
      }
    });

    it("accepts adjustment activities with zero unit price", () => {
      const result = newActivitySchema.safeParse({
        accountId: "acc-123",
        activityType: "ADJUSTMENT",
        activityDate: new Date(),
        assetId: "AAPL",
        quantity: 1,
        unitPrice: 0,
        currency: "USD",
        assetMetadata: {
          name: null,
          kind: null,
          exchangeMic: null,
        },
      });

      expect(result.success).toBe(true);
    });

    it("accepts a cash adjustment without an asset", () => {
      const result = newActivitySchema.safeParse({
        accountId: "acc-123",
        activityType: "ADJUSTMENT",
        activityDate: new Date(),
        assetId: "",
        amount: 25,
        currency: "USD",
      });

      expect(result.success).toBe(true);
    });
  });
});
