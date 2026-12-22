import { describe, expect, it } from "vitest";
import { ActivityType, InstrumentType, METADATA_CONTRACT_MULTIPLIER } from "@/lib/constants";
import { mapActivityTypeToPicker } from "../utils/activity-form-utils";
import { depositFormSchema } from "../components/forms/deposit-form";
import { feeFormSchema } from "../components/forms/fee-form";
import { taxFormSchema } from "../components/forms/tax-form";
import { ACTIVITY_FORM_CONFIG, hasActivityForm } from "./activity-form-config";

describe("trade asset identity defaults", () => {
  it.each(["BUY", "SELL"] as const)(
    "preserves the stored %s instrument type and quote currency without reselection",
    (type) => {
      const defaults = ACTIVITY_FORM_CONFIG[type].getDefaults(
        {
          assetId: "asset-usdt",
          assetSymbol: "USDT",
          instrumentType: InstrumentType.CRYPTO,
          assetQuoteCcy: "USD",
          currency: "CAD",
        },
        [],
      );

      expect(defaults).toMatchObject({
        assetId: "USDT",
        symbolInstrumentType: InstrumentType.CRYPTO,
        symbolQuoteCcy: "USD",
        currency: "CAD",
      });
    },
  );

  it.each(["INTEREST", "DIVIDEND", "SPLIT"] as const)(
    "keeps a stored bond's identity when a row opens as %s",
    (type) => {
      const bond = {
        assetId: "asset-bond",
        assetSymbol: "ZZBOND",
        instrumentType: InstrumentType.BOND,
        assetQuoteCcy: "EUR",
        currency: "EUR",
        activityType: ActivityType.BUY,
      };
      const defaults = ACTIVITY_FORM_CONFIG[type].getDefaults(bond, []);

      expect(defaults).toMatchObject({
        symbol: "ZZBOND",
        existingAssetId: "asset-bond",
        symbolInstrumentType: InstrumentType.BOND,
        symbolQuoteCcy: "EUR",
      });
      // Saved as it opened, the row names the stored asset by id.
      const payload = ACTIVITY_FORM_CONFIG[type].toPayload({
        ...defaults,
        accountId: "acc-eur",
        activityDate: new Date("2026-02-01T10:00:00.000Z"),
        amount: 10,
        splitRatio: 2,
      } as never);
      expect(payload).toMatchObject({ existingAssetId: "asset-bond" });
    },
  );

  it("opens a row without an asset with no asset identity", () => {
    const defaults = ACTIVITY_FORM_CONFIG.INTEREST.getDefaults(
      { activityType: ActivityType.DEPOSIT, currency: "EUR" },
      [],
    );
    expect(defaults).not.toHaveProperty("existingAssetId");
  });
});

describe("deposit contribution source", () => {
  const config = ACTIVITY_FORM_CONFIG.DEPOSIT;
  const defaults = config.getDefaults(
    {
      accountId: "account",
      currency: "USD",
      amount: "100",
      metadata: { contribution_type: "employer", imported: true },
    },
    [],
  );

  it("patches only the source when editing or clearing it", () => {
    const saved = depositFormSchema.parse(defaults);
    expect(saved.contributionType).toBe("employer");
    expect(config.toPayload({ ...saved, contributionType: "employee" })).toMatchObject({
      metadata: { contribution_type: "employee" },
    });
    expect(config.toPayload({ ...saved, contributionType: null })).toHaveProperty("metadata", {
      contribution_type: null,
    });
  });

  it("omits the patch when there is no source", () => {
    const unclassified = depositFormSchema.parse({ ...defaults, contributionType: undefined });
    expect(config.toPayload(unclassified)).not.toHaveProperty("metadata");
  });
});

describe("charge defaults", () => {
  const charges = {
    BUY: ["fee", "tax"],
    SELL: ["fee", "tax"],
    DIVIDEND: ["tax"],
    INTEREST: ["tax"],
  };

  it.each(Object.entries(charges))(
    "leaves %s charges empty when new or saved as 0, so typing replaces them",
    (type, fields) => {
      const config = ACTIVITY_FORM_CONFIG[type as keyof typeof charges];
      const added = config.getDefaults(undefined, []) as Record<string, unknown>;
      const edited = config.getDefaults({ fee: "0", tax: "0" }, []) as Record<string, unknown>;
      const charged = config.getDefaults({ fee: "1.5", tax: "-2" }, []) as Record<string, unknown>;

      for (const field of fields) {
        expect(added[field]).toBeUndefined();
        expect(edited[field]).toBeUndefined();
      }
      expect(charged.tax).toBe(2);
    },
  );
});

describe("fee and tax lines", () => {
  // Payloads are typed per form; only the line-bearing ones carry metadata.
  const metadataOf = (payload: object) => (payload as { metadata?: unknown }).metadata;

  const stored = {
    fee: "9.99",
    tax: "1.5",
    metadata: {
      charges: [
        { category: "fee", label: "Commission", amount: "8.00" },
        { category: "fee", label: "Exchange fee", amount: "1.99" },
        { category: "tax", label: "Stamp duty", amount: "1.50" },
      ],
    },
  };

  it.each(["BUY", "SELL"] as const)("opens and saves a %s's lines", (type) => {
    const config = ACTIVITY_FORM_CONFIG[type];
    const defaults = config.getDefaults(stored, []);
    expect(defaults).toMatchObject({
      feeLines: [
        { label: "Commission", amount: 8 },
        { label: "Exchange fee", amount: 1.99 },
      ],
      taxLines: [{ label: "Stamp duty", amount: 1.5 }],
      hadChargeLines: true,
    });

    expect(metadataOf(config.toPayload(defaults as never))).toEqual({
      charges: [
        { category: "fee", label: "Commission", amount: "8" },
        { category: "fee", label: "Exchange fee", amount: "1.99" },
        { category: "tax", label: "Stamp duty", amount: "1.5" },
      ],
    });
    expect(
      metadataOf(config.toPayload({ ...defaults, feeLines: [], taxLines: [] } as never)),
    ).toEqual({ charges: null });
  });

  it("saves an option's lines next to its contract multiplier", () => {
    const payload = ACTIVITY_FORM_CONFIG.BUY.toPayload({
      symbolInstrumentType: InstrumentType.OPTION,
      contractMultiplier: 10,
      fee: 1,
      feeLines: [{ label: "Commission", amount: 1 }],
    } as never);
    expect(metadataOf(payload)).toEqual({
      [METADATA_CONTRACT_MULTIPLIER]: 10,
      charges: [{ category: "fee", label: "Commission", amount: "1" }],
    });
  });

  it.each(["DIVIDEND", "INTEREST"] as const)(
    "leaves a %s's fee lines alone, having no fee field",
    (type) => {
      const config = ACTIVITY_FORM_CONFIG[type];
      const defaults = config.getDefaults(stored, []);
      expect(defaults).toMatchObject({ chargeLinesLocked: true });
      expect(defaults).not.toHaveProperty("taxLines");
      expect(config.toPayload(defaults as never)).not.toHaveProperty("metadata");
    },
  );

  it.each(["BUY", "DIVIDEND"] as const)("sends no metadata for a %s without lines", (type) => {
    const config = ACTIVITY_FORM_CONFIG[type];
    expect(config.toPayload(config.getDefaults({ tax: "1" }, []) as never)).not.toHaveProperty(
      "metadata",
    );
  });
});

describe("securities transfer defaults", () => {
  it("keeps the stored asset, its kind and quote currency when editing", () => {
    const defaults = ACTIVITY_FORM_CONFIG.TRANSFER.getDefaults(
      {
        activityType: ActivityType.TRANSFER_IN,
        accountId: "a",
        assetId: "asset-bond",
        assetSymbol: "BOND1",
        instrumentType: InstrumentType.BOND,
        assetQuoteCcy: "EUR",
        currency: "EUR",
        quantity: "10",
      },
      [],
    );

    expect(defaults).toMatchObject({
      transferMode: "securities",
      assetId: "BOND1",
      existingAssetId: "asset-bond",
      symbolInstrumentType: InstrumentType.BOND,
      symbolQuoteCcy: "EUR",
    });
  });
});

describe("cash transfer defaults", () => {
  it.each([ActivityType.TRANSFER_OUT, ActivityType.TRANSFER_IN])(
    "derives the execution rate from actual amounts when editing %s",
    (activityType) => {
      const incoming = activityType === ActivityType.TRANSFER_IN;
      const defaults = ACTIVITY_FORM_CONFIG.TRANSFER.getDefaults(
        {
          activityType,
          accountId: incoming ? "b" : "a",
          counterpartAccountId: incoming ? "a" : "b",
          amount: incoming ? "100" : "780",
          counterpartAmount: incoming ? "780" : "100",
          currency: incoming ? "USD" : "HKD",
          counterpartCurrency: incoming ? "HKD" : "USD",
          fxRate: "0.13",
          counterpartFxRate: "7.8",
        },
        [],
      );
      expect(defaults).toMatchObject({
        fromAccountId: "a",
        toAccountId: "b",
        sourceCurrency: "HKD",
        destinationCurrency: "USD",
        sourceAmount: 780,
        destinationAmount: 100,
        transferRate: 0.12820513,
        fxRate: 0.13,
      });
    },
  );
});

describe("charge FX rate", () => {
  it.each([
    ["FEE", feeFormSchema],
    ["TAX", taxFormSchema],
  ] as const)("carries a stated FX rate from defaults to the %s payload", (type, schema) => {
    const config = ACTIVITY_FORM_CONFIG[type];
    const defaults = config.getDefaults(
      { activityType: type, accountId: "a", amount: "5", currency: "EUR", fxRate: "1.08" },
      [],
    );
    const parsed = schema.parse({ ...defaults, activityDate: new Date() });
    expect(config.toPayload(parsed)).toMatchObject({ fxRate: 1.08 });
  });
});

describe("option defaults", () => {
  const option = {
    activityType: ActivityType.BUY,
    instrumentType: "OPTION",
    assetSymbol: "AAPL270618C01234500",
    currency: "CAD",
  };

  it.each(["BUY", "SELL"] as const)(
    "starts the %s quote currency from the option's, not the activity's",
    (type) => {
      const defaults = ACTIVITY_FORM_CONFIG[type].getDefaults(
        { ...option, assetQuoteCcy: "USD" },
        [],
      );
      expect(defaults).toMatchObject({ currency: "CAD", symbolQuoteCcy: "USD" });
    },
  );

  it.each(["BUY", "SELL"] as const)(
    "starts the %s quote currency from the activity's when the option's is unknown",
    (type) => {
      const defaults = ACTIVITY_FORM_CONFIG[type].getDefaults(option, []);
      expect(defaults).toMatchObject({ symbolQuoteCcy: "CAD" });
    },
  );
});

describe("hasActivityForm", () => {
  it("accepts every type the picker can offer", () => {
    for (const pickerType of [
      ActivityType.BUY,
      ActivityType.SELL,
      ActivityType.DEPOSIT,
      ActivityType.WITHDRAWAL,
      ActivityType.DIVIDEND,
      "TRANSFER",
      ActivityType.SPLIT,
      ActivityType.FEE,
      ActivityType.INTEREST,
      ActivityType.TAX,
      ActivityType.CREDIT,
    ]) {
      expect(hasActivityForm(pickerType)).toBe(true);
    }
  });

  it("accepts ADJUSTMENT, which is editable without being offered for creation", () => {
    expect(hasActivityForm(ActivityType.ADJUSTMENT)).toBe(true);
  });

  it("rejects a stored type that has no editor", () => {
    // A needs-review row imported by sync arrives as UNKNOWN, which carries no
    // classification and so has nothing to edit — the caller must offer the
    // picker rather than pin it.
    expect(hasActivityForm(ActivityType.UNKNOWN)).toBe(false);
  });

  it("rejects an absent type", () => {
    expect(hasActivityForm(undefined)).toBe(false);
    expect(hasActivityForm("")).toBe(false);
  });

  it("agrees with the picker mapping for both transfer legs", () => {
    // TRANSFER_IN/OUT are stored types with no form of their own; the picker
    // alias is what has one, so the two helpers have to be used together.
    expect(hasActivityForm(ActivityType.TRANSFER_IN)).toBe(false);
    expect(hasActivityForm(mapActivityTypeToPicker(ActivityType.TRANSFER_IN))).toBe(true);
    expect(hasActivityForm(mapActivityTypeToPicker(ActivityType.TRANSFER_OUT))).toBe(true);
  });
});
describe("conversion defaults", () => {
  it.each(["CONVERSION_OUT", "CONVERSION_IN"])(
    "maps an ADJUSTMENT %s row to the conversion form",
    (subtype) => {
      expect(mapActivityTypeToPicker(ActivityType.ADJUSTMENT, subtype)).toBe("CONVERSION");
      expect(mapActivityTypeToPicker(ActivityType.ADJUSTMENT, subtype.toLowerCase())).toBe(
        "CONVERSION",
      );
    },
  );

  it("keeps other adjustments on the adjustment form", () => {
    expect(mapActivityTypeToPicker(ActivityType.ADJUSTMENT, "RETURN_OF_CAPITAL")).toBe(
      ActivityType.ADJUSTMENT,
    );
    expect(mapActivityTypeToPicker(ActivityType.BUY, "CONVERSION_OUT")).toBe(ActivityType.BUY);
  });

  it.each([
    ["CONVERSION_OUT", "FUNDA", "FUNDB"],
    ["CONVERSION_IN", "FUNDB", "FUNDA"],
    // Any accepted spelling of the subtype.
    ["conversion-out", "FUNDA", "FUNDB"],
  ])("puts each side in place when editing the %s row", (subtype, own, other) => {
    const defaults = ACTIVITY_FORM_CONFIG.CONVERSION.getDefaults(
      {
        id: "row",
        accountId: "acc-1",
        activityType: ActivityType.ADJUSTMENT,
        subtype,
        assetId: `asset-${own}`,
        assetSymbol: own,
        quantity: own === "FUNDA" ? "25" : "40",
        currency: "EUR",
        counterpartAssetId: `asset-${other}`,
        counterpartAssetSymbol: other,
        counterpartQuantity: other === "FUNDA" ? "25" : "40",
        counterpartCurrency: "EUR",
      },
      [],
    );
    expect(defaults).toMatchObject({
      accountId: "acc-1",
      fromAssetId: "FUNDA",
      fromExistingAssetId: "asset-FUNDA",
      fromQuantity: 25,
      toAssetId: "FUNDB",
      toExistingAssetId: "asset-FUNDB",
      toQuantity: 40,
    });
  });

  it.each([
    ["2026-02-03T12:00:00Z", "2026-02-03T10:00:00Z", "2026-02-03T10:00:00Z"],
    ["2026-02-03T10:00:00Z", "2026-02-03T12:00:00Z", "2026-02-03T10:00:00Z"],
  ])("starts at the pair's first row (row %s, other row %s)", (own, other, first) => {
    const defaults = ACTIVITY_FORM_CONFIG.CONVERSION.getDefaults(
      {
        id: "row",
        accountId: "acc-1",
        activityType: ActivityType.ADJUSTMENT,
        subtype: "CONVERSION_IN",
        date: own,
        counterpartDate: other,
      },
      [],
    ) as { activityDate: Date };
    expect(defaults.activityDate.toISOString()).toBe(new Date(first).toISOString());
  });
});

describe("the description field", () => {
  it.each(Object.keys(ACTIVITY_FORM_CONFIG) as (keyof typeof ACTIVITY_FORM_CONFIG)[])(
    "the %s form loads and saves it, and leaves one it did not load out",
    (type) => {
      const config = ACTIVITY_FORM_CONFIG[type];
      const save = (description?: string) => {
        const defaults = config.getDefaults(
          {
            id: "activity-1",
            accountId: "account-1",
            activityType: config.activityType as ActivityType,
            date: "2024-03-15T00:00:00Z",
            currency: "USD",
            amount: "12.40",
            quantity: "1",
            unitPrice: "12.40",
            comment: "Weekly shop",
            description,
          },
          [],
        ) as Record<string, unknown>;
        expect(defaults.comment).toBe("Weekly shop");
        return config.toPayload(defaults as never) as Record<string, unknown>;
      };

      expect(save("CARD TESCO 3021").description).toBe("CARD TESCO 3021");
      // JSON leaves undefined out, so the stored description is kept.
      expect(save().description).toBeUndefined();
    },
  );

  it.each(Object.keys(ACTIVITY_FORM_CONFIG) as (keyof typeof ACTIVITY_FORM_CONFIG)[])(
    "the %s form opens without a note that repeats it, except on a linked row",
    (type) => {
      const config = ACTIVITY_FORM_CONFIG[type];
      const note = (sourceGroupId?: string) =>
        (
          config.getDefaults(
            {
              id: "activity-1",
              accountId: "account-1",
              activityType: config.activityType as ActivityType,
              date: "2024-03-15T00:00:00Z",
              comment: "CARD TESCO 3021",
              description: "CARD TESCO 3021",
              sourceGroupId,
            },
            [],
          ) as { comment?: string | null }
        ).comment;

      expect(note()).toBeNull();
      expect(note("pair")).toBe("CARD TESCO 3021");
    },
  );
});
