import { describe, expect, it } from "vitest";
import { AlternativeAssetKind, type AlternativeAssetHolding } from "@/lib/types";
import {
  assetDetailsSchema,
  formValuesToMetadata,
  getDefaultDetailsFormValues,
  liabilityLoanSetup,
  toLinkedLiability,
  type LiabilityDetailsFormValues,
} from "./asset-details-sheet-schema";

/** Fields only the backend writes, from a loan setup or a loan action. */
const LOAN_FIELDS = [
  "loan_projection",
  "loan_events",
  "renewal_maturity_date",
  "tracking_mode",
  "payment_account_id",
  "escrow_amount",
  "original_amount",
  "origination_date",
  "interest_rate",
];
const expectNoLoanFields = (metadata: Record<string, string>) => {
  for (const field of LOAN_FIELDS) expect(metadata).not.toHaveProperty(field);
};

const projection = {
  version: 1,
  annualRate: 0,
  paymentAmount: 100,
  frequency: "monthly",
  firstPaymentDate: "2026-02-28",
  paymentCount: 12,
};
const metadata = {
  original_amount: "1200",
  origination_date: "2026-01-01",
  interest_rate: "9",
  loan_projection: JSON.stringify(projection),
  loan_events: JSON.stringify([{ type: "renewal", effectiveDate: "2026-09-01", annualRate: 5 }]),
};
const defaults = () =>
  getDefaultDetailsFormValues(AlternativeAssetKind.LIABILITY, "Mortgage", metadata);

describe("correcting original loan terms", () => {
  it("loads actual base terms, including zero interest and a count-only horizon", () => {
    expect(defaults()).toMatchObject({
      interestRate: 0,
      paymentAmount: 100,
      paymentFrequency: "monthly",
      interestMethod: "nominal_periodic",
      automaticLoan: true,
      amortizationYears: 1,
      amortizationMonths: null,
    });
  });

  it("sends the stored amortization back as months, which the backend matches to its end", () => {
    const stored = {
      ...metadata,
      loan_projection: JSON.stringify({
        ...projection,
        frequency: "biweekly",
        firstPaymentDate: "2021-07-15",
        paymentCount: undefined,
        amortizationEndDate: "2046-06-15",
      }),
    };
    const values = getDefaultDetailsFormValues(
      AlternativeAssetKind.LIABILITY,
      "Mortgage",
      stored,
    ) as LiabilityDetailsFormValues;
    expect(values).toMatchObject({ amortizationYears: 25, amortizationMonths: null });
    expect(liabilityLoanSetup(values).schedule).toMatchObject({
      frequency: "biweekly",
      firstPaymentDate: "2021-07-15",
      amortizationMonths: 300,
    });
  });

  it("saves corrected terms as a loan setup, never as loan fields in the metadata", () => {
    const values = assetDetailsSchema.parse({
      ...defaults(),
      interestRate: 6,
      paymentAmount: 60,
      paymentFrequency: "biweekly",
      interestMethod: "semiannual",
      firstPaymentDate: new Date(2026, 0, 15),
      amortizationYears: 2,
      amortizationMonths: null,
      originalAmount: 1500,
    }) as LiabilityDetailsFormValues;
    expect(liabilityLoanSetup(values)).toEqual({
      originalAmount: 1500,
      originationDate: "2026-01-01",
      interestRate: 6,
      schedule: {
        frequency: "biweekly",
        interestMethod: "semiannual",
        firstPaymentDate: "2026-01-15",
        amortizationMonths: 24,
        paymentAmount: 60,
        renewalMaturity: undefined,
        paymentAccountId: undefined,
        escrowAmount: undefined,
      },
    });
    expectNoLoanFields(formValuesToMetadata(values));
  });

  it("rejects missing terms and invalid payment dates", () => {
    for (const changes of [
      { interestRate: null },
      { paymentAmount: null },
      { paymentAmount: 0 },
      { firstPaymentDate: new Date(2025, 0, 1) },
      { amortizationYears: null, amortizationMonths: null },
      { amortizationYears: 0, amortizationMonths: 0 },
    ]) {
      expect(assetDetailsSchema.safeParse({ ...defaults(), ...changes }).success).toBe(false);
    }
  });

  it("explains a zero payment with its own message", () => {
    const result = assetDetailsSchema.safeParse({ ...defaults(), paymentAmount: 0 });
    expect(result.success).toBe(false);
    if (!result.success) {
      const messages = result.error.issues
        .filter((issue) => issue.path[0] === "paymentAmount")
        .map((issue) => issue.message);
      expect(messages[0]).toBe("asset:loanActions.validation.payment_positive");
    }
  });

  it("explains a term over 100 years with its own message", () => {
    for (const [field, value] of [
      ["amortizationYears", 101],
      ["amortizationMonths", 1201],
    ] as const) {
      const result = assetDetailsSchema.safeParse({ ...defaults(), [field]: value });
      expect(result.success).toBe(false);
      if (!result.success) {
        const messages = result.error.issues
          .filter((issue) => issue.path[0] === field)
          .map((issue) => issue.message);
        expect(messages[0]).toBe("asset:loanActions.validation.term_too_long");
      }
    }
  });

  it("sends renewal maturity with the schedule, and none once cleared", () => {
    const values = assetDetailsSchema.parse({
      ...defaults(),
      renewalMaturity: new Date(2026, 5, 15),
    }) as LiabilityDetailsFormValues;
    expect(liabilityLoanSetup(values).schedule?.renewalMaturity).toBe("2026-06-15");
    expect(
      liabilityLoanSetup({ ...values, renewalMaturity: null }).schedule?.renewalMaturity,
    ).toBeUndefined();
  });

  it("keeps manual liabilities manual and accepts their optional terms", () => {
    const values = getDefaultDetailsFormValues(AlternativeAssetKind.LIABILITY, "Manual", {
      tracking_mode: "manual",
    }) as LiabilityDetailsFormValues;
    expect(assetDetailsSchema.safeParse(values).success).toBe(true);
    expect(liabilityLoanSetup(values).schedule).toBeUndefined();
    expectNoLoanFields(formValuesToMetadata(values));
  });
});

it("rejects a first payment on the origination day", () => {
  const sameDay = {
    ...metadata,
    loan_projection: JSON.stringify({ ...projection, firstPaymentDate: "2026-01-01" }),
  };
  expect(
    assetDetailsSchema.safeParse(
      getDefaultDetailsFormValues(AlternativeAssetKind.LIABILITY, "Mortgage", sameDay),
    ).success,
  ).toBe(false);
});

it("lets a loan created before payment schedules opt into calculated payments", () => {
  // Released versions stored only these fields, sometimes under the older names.
  const released = { sub_type: "mortgage", purchase_price: "1200", purchase_date: "2026-01-01" };
  const values = getDefaultDetailsFormValues(AlternativeAssetKind.LIABILITY, "Mortgage", released);
  expect(values).toMatchObject({
    automaticLoan: false,
    originalAmount: 1200,
    paymentFrequency: "monthly",
  });
  expect(liabilityLoanSetup(values as LiabilityDetailsFormValues)).toEqual({
    originalAmount: 1200,
    originationDate: "2026-01-01",
    interestRate: undefined,
  });

  const scheduled = assetDetailsSchema.parse({
    ...values,
    automaticLoan: true,
    interestRate: 0,
    paymentAmount: 100,
    firstPaymentDate: new Date(2026, 1, 1),
    amortizationYears: 1,
  }) as LiabilityDetailsFormValues;
  expect(liabilityLoanSetup(scheduled).schedule).toMatchObject({
    paymentAmount: 100,
    firstPaymentDate: "2026-02-01",
    amortizationMonths: 12,
  });
  expectNoLoanFields(formValuesToMetadata(scheduled));
});

describe("the paid from account", () => {
  const liability = (extra: Record<string, unknown> = {}) =>
    getDefaultDetailsFormValues(AlternativeAssetKind.LIABILITY, "Mortgage", {
      ...metadata,
      ...extra,
    }) as LiabilityDetailsFormValues;

  it("loads the stored account and escrow", () => {
    expect(liability({ payment_account_id: "chequing", escrow_amount: "250" })).toMatchObject({
      paymentAccountId: "chequing",
      escrowAmount: 250,
    });
    expect(liability()).toMatchObject({ paymentAccountId: null, escrowAmount: null });
  });

  it("is saved with the loan setup, never with the metadata", () => {
    const values = { ...liability(), paymentAccountId: "chequing", escrowAmount: 100 };
    expect(liabilityLoanSetup(values).schedule).toMatchObject({
      paymentAccountId: "chequing",
      escrowAmount: 100,
    });
    expectNoLoanFields(formValuesToMetadata(values));
  });

  it("is not sent for a manual loan", () => {
    const values = { ...liability(), automaticLoan: false, paymentAccountId: "chequing" };
    expect(liabilityLoanSetup(values).schedule).toBeUndefined();
  });
});

it("lists an unavailable linked balance without an amount, but keeps a recorded zero", () => {
  const holding = {
    id: "loan",
    name: "Manual loan",
    kind: "liability",
    currency: "USD",
    marketValue: "0",
    loan: { balanceSource: null },
  } as AlternativeAssetHolding;
  expect(toLinkedLiability(holding)).toEqual({ id: "loan", name: "Manual loan" });
  expect(
    toLinkedLiability({ ...holding, loan: { ...holding.loan!, balanceSource: "recorded" } }),
  ).toEqual({ id: "loan", name: "Manual loan", balance: "0" });
  expect(toLinkedLiability({ ...holding, loan: undefined }).balance).toBe("0");
});

it("sends a cleared description or address so the saved one is removed", () => {
  for (const kind of [
    AlternativeAssetKind.VEHICLE,
    AlternativeAssetKind.COLLECTIBLE,
    AlternativeAssetKind.PRECIOUS_METAL,
    AlternativeAssetKind.OTHER,
  ]) {
    const saved = { description: "Old" };
    const values = getDefaultDetailsFormValues(kind, "Asset", saved);
    expect(
      formValuesToMetadata({ ...values, description: "" } as typeof values, saved),
    ).toHaveProperty("description", "");
  }
  const savedProperty = { address: "1 Main St" };
  const property = getDefaultDetailsFormValues(
    AlternativeAssetKind.PROPERTY,
    "Home",
    savedProperty,
  );
  expect(
    formValuesToMetadata({ ...property, address: "" } as typeof property, savedProperty),
  ).toHaveProperty("address", "");
});

it("leaves out a description or address that was already blank", () => {
  for (const kind of [
    AlternativeAssetKind.VEHICLE,
    AlternativeAssetKind.COLLECTIBLE,
    AlternativeAssetKind.PRECIOUS_METAL,
    AlternativeAssetKind.OTHER,
  ]) {
    const values = getDefaultDetailsFormValues(kind, "Asset", {});
    expect(formValuesToMetadata(values, {})).not.toHaveProperty("description");
  }
  const property = getDefaultDetailsFormValues(AlternativeAssetKind.PROPERTY, "Home", {});
  expect(formValuesToMetadata(property, {})).not.toHaveProperty("address");
});

describe("ownership percentage", () => {
  const property = (ownership?: string) =>
    getDefaultDetailsFormValues(
      AlternativeAssetKind.PROPERTY,
      "Beach House",
      ownership ? { ownership_pct: ownership } : undefined,
    );

  it("loads and saves the stored share", () => {
    const values = property("50");
    expect(values.ownershipPct).toBe(50);
    expect(formValuesToMetadata(values).ownership_pct).toBe("50");
  });

  it("sends an empty value when cleared so the stored share is removed", () => {
    const values = { ...property("50"), ownershipPct: null };
    expect(formValuesToMetadata(values, { ownership_pct: "50" }).ownership_pct).toBe("");
  });

  it("leaves the share out when none was stored or entered", () => {
    expect(formValuesToMetadata(property(), {})).not.toHaveProperty("ownership_pct");
  });

  it("leaves a malformed stored share alone when saving another edit", () => {
    // The backend counts it as 100%, so the form must not turn it into 50%.
    const saved = { ownership_pct: "50garbage" };
    const values = property(saved.ownership_pct);
    expect(values.ownershipPct).toBeNull();
    expect(formValuesToMetadata({ ...values, notes: "New roof" }, saved)).not.toHaveProperty(
      "ownership_pct",
    );
  });

  it("accepts shares above 0 up to 100", () => {
    const parse = (ownershipPct: number) =>
      assetDetailsSchema.safeParse({ ...property(), ownershipPct }).success;
    expect(parse(0)).toBe(false);
    expect(parse(0.5)).toBe(true);
    expect(parse(100)).toBe(true);
    expect(parse(100.01)).toBe(false);
  });
});
