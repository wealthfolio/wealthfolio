import { describe, expect, it } from "vitest";
import { ACTIVITY_SUBTYPES, AccountType, ActivityType, ImportFormat } from "@/lib/constants";
import type { InterpretedActivity } from "@/lib/types";
import {
  draftToActivityImport,
  getHeaderFields,
  reconcileExpenseReversalBoundary,
} from "./draft-utils";
import { applyAssetResolution, buildImportAssetCandidateFromDraft } from "./asset-review-utils";
import { draftsFromStatement, type StatementDraftContext } from "./statement-drafts";
import type { DraftActivity } from "../context";

const headers = [
  ImportFormat.DATE,
  ImportFormat.ACTIVITY_TYPE,
  ImportFormat.AMOUNT,
  ImportFormat.CURRENCY,
];

const baseContext: StatementDraftContext = {
  parsedRows: [],
  headers,
  fieldMappings: {
    [ImportFormat.DATE]: ImportFormat.DATE,
    [ImportFormat.ACTIVITY_TYPE]: ImportFormat.ACTIVITY_TYPE,
    [ImportFormat.AMOUNT]: ImportFormat.AMOUNT,
    [ImportFormat.CURRENCY]: ImportFormat.CURRENCY,
  },
  accountMappings: {},
  defaultCurrency: "USD",
  defaultAccountId: "account-1",
};

/** A row as the statement interpreter returns it; missing values are null. */
function interpreted(overrides: Partial<InterpretedActivity>): InterpretedActivity {
  return {
    sourceRow: 0,
    lineNumber: 1,
    date: "2024-03-15T00:00:00.000Z",
    activityType: null,
    subtype: null,
    symbol: null,
    symbolName: null,
    isin: null,
    instrumentType: null,
    exchangeMic: null,
    quoteCcy: null,
    quoteMode: null,
    providerId: null,
    providerSymbol: null,
    quantity: null,
    unitPrice: null,
    amount: null,
    fee: null,
    tax: null,
    fxRate: null,
    currency: null,
    accountId: null,
    comment: null,
    isExternal: null,
    sourceRecordId: null,
    ...overrides,
  };
}

function createDrafts(
  rows: Partial<InterpretedActivity>[],
  context: Partial<StatementDraftContext> = {},
): DraftActivity[] {
  return draftsFromStatement(
    {
      activities: rows.map((row, sourceRow) =>
        interpreted({ sourceRow, lineNumber: sourceRow + 1, ...row }),
      ),
      diagnostics: [],
    },
    { ...baseContext, ...context },
  );
}

function createSingleDraft(
  row: Partial<InterpretedActivity>,
  context: Partial<StatementDraftContext> = {},
): DraftActivity {
  const [draft] = createDrafts([row], context);
  expect(draft).toBeDefined();
  return draft;
}

const cashAccount = { accountTypeById: new Map([["account-1", AccountType.CASH]]) };

describe("expense reversal boundary reconciliation", () => {
  const accountTypes = new Map([
    ["cash-account", AccountType.CASH],
    ["securities-account", AccountType.SECURITIES],
  ]);
  const reimbursementDraft: DraftActivity = {
    rowIndex: 0,
    rawRow: [],
    activityDate: "2026-08-11T00:00:00.000Z",
    accountId: "cash-account",
    activityType: ActivityType.CREDIT,
    subtype: ACTIVITY_SUBTYPES.REIMBURSEMENT,
    isExternal: true,
    boundaryInference: "expense-reversal",
    currency: "USD",
    status: "valid",
    errors: {},
    warnings: {},
    isEdited: false,
  };

  it("clears the inferred boundary when a cash reimbursement moves to a securities account", () => {
    expect(
      reconcileExpenseReversalBoundary(
        reimbursementDraft,
        { accountId: "securities-account" },
        accountTypes,
      ),
    ).toEqual({ accountId: "securities-account", isExternal: undefined });
  });

  it("adds the inferred boundary when a securities reimbursement moves to a cash account", () => {
    expect(
      reconcileExpenseReversalBoundary(
        { ...reimbursementDraft, accountId: "securities-account", isExternal: undefined },
        { accountId: "cash-account" },
        accountTypes,
      ),
    ).toEqual({ accountId: "cash-account", isExternal: true });
  });

  it("clears a stale boundary when a reimbursement is reclassified as a refund", () => {
    expect(
      reconcileExpenseReversalBoundary(
        reimbursementDraft,
        { subtype: ACTIVITY_SUBTYPES.REFUND },
        accountTypes,
      ),
    ).toEqual({
      subtype: ACTIVITY_SUBTYPES.REFUND,
      isExternal: undefined,
      boundaryInference: undefined,
    });
  });

  it("recomputes an inferred merchant refund when its account changes", () => {
    const merchantRefundDraft: DraftActivity = {
      ...reimbursementDraft,
      subtype: ACTIVITY_SUBTYPES.REFUND,
    };

    const movedToSecurities = reconcileExpenseReversalBoundary(
      merchantRefundDraft,
      { accountId: "securities-account" },
      accountTypes,
    );
    expect(movedToSecurities).toEqual({
      accountId: "securities-account",
      isExternal: undefined,
    });

    expect(
      reconcileExpenseReversalBoundary(
        { ...merchantRefundDraft, ...movedToSecurities },
        { accountId: "cash-account" },
        accountTypes,
      ),
    ).toEqual({ accountId: "cash-account", isExternal: true });
  });

  it("preserves an explicit boundary edit", () => {
    expect(
      reconcileExpenseReversalBoundary(
        reimbursementDraft,
        { accountId: "securities-account", isExternal: true },
        accountTypes,
      ),
    ).toEqual({ accountId: "securities-account", isExternal: true });
  });

  it("preserves an explicit false boundary across later edits", () => {
    expect(
      reconcileExpenseReversalBoundary(
        { ...reimbursementDraft, isExternal: false },
        { accountId: "securities-account" },
        accountTypes,
      ),
    ).toEqual({ accountId: "securities-account" });
  });
});

describe("drafts from interpreted rows", () => {
  it("uses the resolved asset currency for security rows when the CSV has no currency column", () => {
    const draft = createSingleDraft(
      {
        activityType: ActivityType.BUY,
        symbol: "KWEB",
        quantity: "10",
        unitPrice: "28.50",
        amount: "285.00",
        fee: "0",
      },
      { defaultCurrency: "CAD" },
    );

    expect(draft.currency).toBe("CAD");
    expect(draft.currencySource).toBe("default");

    const [resolved] = applyAssetResolution(
      [draft],
      draft.assetCandidateKey ?? "",
      {
        kind: "INVESTMENT",
        name: "KraneShares CSI China Internet ETF",
        displayCode: "KWEB",
        isActive: true,
        quoteMode: "MARKET",
        quoteCcy: "USD",
        instrumentType: "EQUITY",
        instrumentSymbol: "KWEB",
        instrumentExchangeMic: "ARCX",
      },
      { importAssetKey: draft.assetCandidateKey },
    );

    expect(resolved.currency).toBe("USD");
    expect(resolved.currencySource).toBe("resolved");
    expect(draftToActivityImport(resolved).currency).toBe("USD");
  });

  it("does not serialize quote-unit asset currency when the CSV has no currency column", () => {
    const draft = createSingleDraft({
      activityType: ActivityType.BUY,
      symbol: "VOD.L",
      quantity: "10",
      unitPrice: "75.00",
      amount: "750.00",
      fee: "0",
    });

    const [resolved] = applyAssetResolution(
      [draft],
      draft.assetCandidateKey ?? "",
      {
        kind: "INVESTMENT",
        name: "Vodafone Group Public Limited Company",
        displayCode: "VOD.L",
        isActive: true,
        quoteMode: "MARKET",
        quoteCcy: "GBp",
        instrumentType: "EQUITY",
        instrumentSymbol: "VOD",
        instrumentExchangeMic: "XLON",
      },
      { importAssetKey: draft.assetCandidateKey },
    );

    expect(resolved.currency).toBe("USD");
    expect(resolved.currencySource).toBe("default");
    expect(resolved.quoteCcy).toBe("GBp");
    expect(draftToActivityImport(resolved).currency).toBe("");
  });

  it("preserves an explicit CSV currency even when the resolved asset quote currency differs", () => {
    const draft = createSingleDraft(
      {
        activityType: ActivityType.BUY,
        symbol: "KWEB",
        quantity: "10",
        unitPrice: "28.50",
        amount: "285.00",
        fee: "0",
        currency: "CAD",
      },
      { defaultCurrency: "CAD" },
    );

    expect(draft.currency).toBe("CAD");
    expect(draft.currencySource).toBe("csv");

    const [resolved] = applyAssetResolution(
      [draft],
      draft.assetCandidateKey ?? "",
      {
        kind: "INVESTMENT",
        name: "KraneShares CSI China Internet ETF",
        displayCode: "KWEB",
        isActive: true,
        quoteMode: "MARKET",
        quoteCcy: "USD",
        instrumentType: "EQUITY",
        instrumentSymbol: "KWEB",
        instrumentExchangeMic: "ARCX",
      },
      { importAssetKey: draft.assetCandidateKey },
    );

    expect(resolved.currency).toBe("CAD");
    expect(resolved.currencySource).toBe("csv");
    expect(resolved.quoteCcy).toBe("USD");
    expect(draftToActivityImport(resolved).currency).toBe("CAD");
  });

  it("carries provider config from symbol mapping into the final import payload", () => {
    const draft = createSingleDraft({
      activityType: ActivityType.BUY,
      symbol: "SHOP",
      exchangeMic: "XTSE",
      quoteCcy: "CAD",
      instrumentType: "EQUITY",
      providerId: "YAHOO",
      providerSymbol: "SHOP.TO",
      quantity: "1",
      unitPrice: "100",
      currency: "CAD",
    });

    expect(draft.providerId).toBe("YAHOO");
    expect(draft.providerSymbol).toBe("SHOP.TO");
    expect(draftToActivityImport(draft).providerId).toBe("YAHOO");
    expect(draftToActivityImport(draft).providerSymbol).toBe("SHOP.TO");
  });

  it("carries a statement's own record id into the final import payload", () => {
    const draft = {
      ...createSingleDraft({ activityType: ActivityType.DEPOSIT, amount: "10", currency: "USD" }),
      sourceRecordId: "ofx:cc:4500000000001234:C-1",
    };
    expect(draftToActivityImport(draft).sourceRecordId).toBe("ofx:cc:4500000000001234:C-1");
  });

  it("uses a tax column as the cash amount for standalone tax activities", () => {
    const draft = createSingleDraft({
      activityType: ActivityType.TAX,
      amount: "58.22",
      currency: "USD",
    });

    expect(draft.status).toBe("valid");

    const payload = draftToActivityImport(draft);
    expect(payload.amount).toBe("58.22");
    expect(payload.tax).toBeUndefined();
  });

  it("infers Wealthsimple FxExchange transfer direction from signed amount", () => {
    const drafts = createDrafts([
      {
        activityType: ActivityType.TRANSFER_IN,
        subtype: "FXEXCHANGE",
        amount: "32.93",
        currency: "CAD",
        isExternal: false,
      },
      {
        activityType: ActivityType.TRANSFER_OUT,
        subtype: "FXEXCHANGE",
        amount: "24.33",
        currency: "USD",
        isExternal: false,
      },
    ]);

    expect(draftToActivityImport(drafts[0]).subtype).toBe("FXEXCHANGE");
    expect(draftToActivityImport(drafts[1]).subtype).toBe("FXEXCHANGE");
  });

  it("does not serialize stale external flags for activities without boundary semantics", () => {
    const draft = createSingleDraft({
      activityType: ActivityType.TRANSFER_IN,
      amount: "250.00",
      currency: "USD",
      isExternal: true,
    });

    expect(draft.isExternal).toBe(true);
    expect(
      draftToActivityImport({
        ...draft,
        activityType: ActivityType.DEPOSIT,
      }).isExternal,
    ).toBeUndefined();
  });

  it("imports an untyped cash credit without assigning refund or external-flow semantics", () => {
    const draft = createSingleDraft(
      { activityType: ActivityType.CREDIT, amount: "100.00", currency: "USD" },
      { ...cashAccount, parsedRows: [["2024-03-15", "CREDIT", "100.00", "USD"]] },
    );
    const imported = draftToActivityImport(draft);
    expect(imported.activityType).toBe(ActivityType.CREDIT);
    expect(imported.subtype).toBeUndefined();
    expect(imported.isExternal).toBeUndefined();
  });

  it("infers external boundaries from unambiguous cash-account reversal labels", () => {
    const labels = ["MERCHANT REFUND", "CASH BACK", "REIMBURSEMENT"];
    const subtypes = [
      ACTIVITY_SUBTYPES.REFUND,
      ACTIVITY_SUBTYPES.REBATE,
      ACTIVITY_SUBTYPES.REIMBURSEMENT,
    ];
    const drafts = createDrafts(
      subtypes.map((subtype) => ({
        activityType: ActivityType.CREDIT,
        subtype,
        amount: "25.00",
        currency: "USD",
      })),
      { ...cashAccount, parsedRows: labels.map((label) => ["2024-03-15", label, "25.00", "USD"]) },
    );

    expect(drafts.every((draft) => draft.isExternal === true)).toBe(true);
    expect(drafts.every((draft) => draft.boundaryInference === "expense-reversal")).toBe(true);
    expect(drafts.every((draft) => draftToActivityImport(draft).isExternal === true)).toBe(true);
  });

  it("keeps ambiguous cash-account refund and rebate labels internal by default", () => {
    const labels = ["REFUND", "REBATE"];
    const drafts = createDrafts(
      [ACTIVITY_SUBTYPES.REFUND, ACTIVITY_SUBTYPES.REBATE].map((subtype) => ({
        activityType: ActivityType.CREDIT,
        subtype,
        amount: "25.00",
        currency: "USD",
      })),
      { ...cashAccount, parsedRows: labels.map((label) => ["2024-03-15", label, "25.00", "USD"]) },
    );

    expect(drafts.every((draft) => draft.isExternal === undefined)).toBe(true);
  });

  it("shows the BONUS default and preserves an explicit false import override", () => {
    const draft = createSingleDraft(
      {
        activityType: ActivityType.CREDIT,
        subtype: ACTIVITY_SUBTYPES.BONUS,
        amount: "25.00",
        currency: "USD",
      },
      {
        ...cashAccount,
        parsedRows: [["2024-03-15", "CREDIT", "25.00", "USD", "BONUS"]],
        headers: [...headers, ImportFormat.SUBTYPE],
        fieldMappings: {
          ...baseContext.fieldMappings,
          [ImportFormat.SUBTYPE]: ImportFormat.SUBTYPE,
        },
      },
    );

    expect(draft.isExternal).toBe(true);
    expect(draftToActivityImport({ ...draft, isExternal: false }).isExternal).toBe(false);
  });

  it("serializes an explicit boundary for any credit subtype", () => {
    const draft = createSingleDraft({
      activityType: ActivityType.CREDIT,
      amount: "25.00",
      currency: "USD",
    });

    expect(draftToActivityImport({ ...draft, isExternal: true }).isExternal).toBe(true);
  });

  it("keeps the same refund internal when imported into a securities account", () => {
    const draft = createSingleDraft(
      {
        activityType: ActivityType.CREDIT,
        subtype: ACTIVITY_SUBTYPES.REFUND,
        amount: "25.00",
        currency: "USD",
      },
      {
        accountTypeById: new Map([["account-1", AccountType.SECURITIES]]),
        parsedRows: [["2024-03-15", "REFUND", "25.00", "USD"]],
      },
    );

    expect(draft.isExternal).toBeUndefined();
    expect(draftToActivityImport(draft).isExternal).toBeUndefined();
  });

  it("accepts a positive split ratio from the amount column", () => {
    const draft = createSingleDraft({
      activityType: ActivityType.SPLIT,
      symbol: "NVDA",
      amount: "3",
      currency: "USD",
    });

    expect(draft.status).toBe("valid");
    expect(draft.errors).toEqual({});
  });

  it("keeps Wealthsimple split rows in review when the ratio amount is blank", () => {
    const draft = createSingleDraft({
      activityType: ActivityType.SPLIT,
      symbol: "AAPL",
      quantity: "3",
    });

    expect(draft.status).toBe("error");
    expect(draft.errors.amount).toEqual(["Amount (split ratio) must be greater than 0"]);
  });

  it("rejects zero split ratios", () => {
    const draft = createSingleDraft({
      activityType: ActivityType.SPLIT,
      symbol: "NVDA",
      amount: "0",
      currency: "USD",
    });

    expect(draft.status).toBe("error");
    expect(draft.errors.amount).toEqual(["Amount (split ratio) must be greater than 0"]);
  });

  it("marks rows as invalid until the activity type is explicitly mapped", () => {
    const draft = createSingleDraft({ amount: "1000.00", currency: "USD" });

    expect(draft.status).toBe("error");
    expect(draft.errors.activityType).toContain("Activity type is required");
  });

  it("accepts dividend in kind with amount instead of unit price", () => {
    const draft = createSingleDraft({
      activityType: ActivityType.DIVIDEND,
      subtype: ACTIVITY_SUBTYPES.DIVIDEND_IN_KIND,
      symbol: "AAPL",
      quantity: "2",
      amount: "100",
      currency: "USD",
    });

    expect(draft.errors).toEqual({});
    expect(draft.status).toBe("valid");
  });

  it("keeps mismatched known subtype labels as inert metadata", () => {
    const draft = createSingleDraft({
      activityType: ActivityType.DIVIDEND,
      subtype: ACTIVITY_SUBTYPES.STAKING_REWARD,
      symbol: "AAPL",
      amount: "100",
      currency: "USD",
    });

    expect(draft.status).toBe("valid");
    expect(draft.errors.subtype).toBeUndefined();
    expect(draftToActivityImport(draft).subtype).toBe(ACTIVITY_SUBTYPES.STAKING_REWARD);
  });

  it("preserves unknown provider subtype labels without separator normalization", () => {
    const providerSubtype = "Broker Label-Test";
    const draft = createSingleDraft({
      activityType: ActivityType.DIVIDEND,
      subtype: providerSubtype,
      symbol: "AAPL",
      amount: "100",
      currency: "USD",
    });

    expect(draft.status).toBe("valid");
    expect(draft.errors.subtype).toBeUndefined();
    expect(draftToActivityImport(draft).subtype).toBe(providerSubtype);
  });

  it("canonicalizes position intent subtype aliases without treating them as errors", () => {
    const draft = createSingleDraft({
      activityType: ActivityType.BUY,
      subtype: ACTIVITY_SUBTYPES.POSITION_OPEN,
      symbol: "AAPL251219C00200000",
      quantity: "1",
      unitPrice: "5",
      currency: "USD",
    });

    expect(draft.status).toBe("valid");
    expect(draft.errors.subtype).toBeUndefined();
    expect(draftToActivityImport(draft).subtype).toBe(ACTIVITY_SUBTYPES.POSITION_OPEN);
  });

  it("canonicalizes stock short subtype aliases", () => {
    const draft = createSingleDraft({
      activityType: ActivityType.SELL,
      subtype: ACTIVITY_SUBTYPES.POSITION_OPEN,
      symbol: "AAPL",
      quantity: "1",
      unitPrice: "200",
      currency: "USD",
    });

    expect(draft.status).toBe("valid");
    expect(draftToActivityImport(draft).subtype).toBe(ACTIVITY_SUBTYPES.POSITION_OPEN);
  });

  it("rejects investment activities for credit card imports", () => {
    const draft = createSingleDraft(
      { activityType: ActivityType.BUY, amount: "1000.00", currency: "USD" },
      {
        defaultAccountId: "card-1",
        validAccountIds: new Set(["card-1"]),
        accountTypeById: new Map([["card-1", AccountType.CREDIT_CARD]]),
      },
    );

    expect(draft.status).toBe("error");
    expect(draft.errors.activityType).toContain(
      "Credit card imports only support charges, payments, transfers out, refunds, fees, and interest",
    );
  });

  it("accepts charges for credit card imports", () => {
    const draft = createSingleDraft(
      { activityType: ActivityType.WITHDRAWAL, amount: "1000.00", currency: "USD" },
      {
        defaultAccountId: "card-1",
        validAccountIds: new Set(["card-1"]),
        accountTypeById: new Map([["card-1", AccountType.CREDIT_CARD]]),
      },
    );

    expect(draft.errors.activityType).toBeUndefined();
  });
});

describe("drafts from interpreted rows: ISIN fallback for a name in Symbol", () => {
  const fund = "PARAG PARIKH FLEXI CAP FUND - DIRECT PLAN";

  it("resolves by the valid ISIN and keeps the name", () => {
    const draft = createSingleDraft(
      {
        activityType: ActivityType.BUY,
        symbol: "INF879O01027",
        symbolName: fund,
        isin: "INF879O01027",
        quantity: "10",
        unitPrice: "90",
      },
      { defaultCurrency: "INR" },
    );

    expect(draft.assetCandidateKey).toContain("INF879O01027");
    expect(draft.assetCandidateKey).not.toContain(fund);
  });

  it.each([ActivityType.TRANSFER_IN, ActivityType.TRANSFER_OUT])(
    "sends only security transfers with a quantity or price to asset review for %s",
    (activityType) => {
      const [stock, fundTransfer, cash, incomplete] = createDrafts(
        [
          { symbol: "MSFT", quantity: "0.692" },
          { symbol: "INF879O01027", symbolName: fund, isin: "INF879O01027", unitPrice: "90" },
          { symbol: "CASH:USD", quantity: "1" },
          { symbol: "AAPL", quantity: "0", unitPrice: "0" },
        ].map((row) => ({ ...row, activityType, isExternal: true })),
      );

      expect(buildImportAssetCandidateFromDraft(stock)?.symbol).toBe("MSFT");
      expect(buildImportAssetCandidateFromDraft(fundTransfer)?.symbol).toBe("INF879O01027");
      expect(buildImportAssetCandidateFromDraft(cash)).toBeNull();
      expect(buildImportAssetCandidateFromDraft(incomplete)).toBeNull();
    },
  );

  it.each([ActivityType.DIVIDEND, ActivityType.ADJUSTMENT])(
    "keeps cash and placeholder symbols out of asset resolution for %s",
    (activityType) => {
      for (const symbol of ["$CASH-USD", "----"]) {
        const draft = createSingleDraft({
          activityType,
          symbol,
          isin: "US0378331005",
          quantity: "1",
          unitPrice: "10",
        });

        expect(buildImportAssetCandidateFromDraft(draft)).toBeNull();
      }
    },
  );
});

describe("getHeaderFields", () => {
  it("lists every field reading a header, fallback headers included", () => {
    const headerFields = getHeaderFields(
      {
        [ImportFormat.SYMBOL]: "symbol",
        [ImportFormat.ISIN]: "symbol",
        [ImportFormat.COMMENT]: ["trade_id", "order_id", "trade_id"],
        [ImportFormat.FEE]: "",
      },
      [ImportFormat.SYMBOL, ImportFormat.ISIN, ImportFormat.COMMENT, ImportFormat.FEE],
    );

    expect(Object.fromEntries(headerFields)).toEqual({
      symbol: [ImportFormat.SYMBOL, ImportFormat.ISIN],
      trade_id: [ImportFormat.COMMENT],
      order_id: [ImportFormat.COMMENT],
    });
  });

  it("leaves out fields the import does not read", () => {
    const headerFields = getHeaderFields(
      { [ImportFormat.AMOUNT]: "amount", [ImportFormat.SYMBOL]: "symbol" },
      [ImportFormat.AMOUNT],
    );

    expect(headerFields.has("symbol")).toBe(false);
    expect(headerFields.get("amount")).toEqual([ImportFormat.AMOUNT]);
  });
});

describe("createDraftActivities statement text and notes", () => {
  const textHeaders = [...headers, ImportFormat.DESCRIPTION, ImportFormat.NOTES];
  const textMapping = {
    ...baseMapping,
    fieldMappings: {
      ...baseMapping.fieldMappings,
      [ImportFormat.DESCRIPTION]: ImportFormat.DESCRIPTION,
      [ImportFormat.NOTES]: ImportFormat.NOTES,
    },
  };

  function draftFor(row: string[]) {
    const [draft] = createDraftActivities([row], textHeaders, textMapping, parseConfig, "a-1");
    expect(draft).toBeDefined();
    return draft;
  }

  it("keeps a description-only row's text out of the notes", () => {
    const draft = draftFor(["2024-03-15", "WITHDRAWAL", "12.40", "USD", "CARD TESCO 3021", ""]);

    expect(draft.description).toBe("CARD TESCO 3021");
    expect(draft.comment).toBe("");
    const row = draftToActivityImport(draft);
    expect(row.description).toBe("CARD TESCO 3021");
    expect(row.comment).toBe("");
  });

  it("fills a notes column apart from the description", () => {
    const draft = draftFor([
      "2024-03-15",
      "WITHDRAWAL",
      "12.40",
      "USD",
      "CARD TESCO 3021",
      "Weekly shop",
    ]);

    expect(draftToActivityImport(draft)).toMatchObject({
      description: "CARD TESCO 3021",
      comment: "Weekly shop",
    });
  });

  it("sends a blank description cell as empty, and no description column as none", () => {
    const draft = draftFor(["2024-03-15", "WITHDRAWAL", "12.40", "USD", "  ", "Weekly shop"]);
    expect(draftToActivityImport(draft).description).toBe("");

    const [noColumn] = createDraftActivities(
      [["2024-03-15", "WITHDRAWAL", "12.40", "USD"]],
      headers,
      baseMapping,
      parseConfig,
      "a-1",
    );
    expect(draftToActivityImport(noColumn).description).toBeUndefined();
  });

  it("sends blank notes as empty also from a fallback list, and drops a CRLF ending", () => {
    const listHeaders = [...headers, "Notes", "Memo", "Description"];
    const [draft] = createDraftActivities(
      [["2024-03-15", "WITHDRAWAL", "12.40", "USD", " ", "", "CARD TESCO 3021\r"]],
      listHeaders,
      {
        ...baseMapping,
        fieldMappings: {
          ...baseMapping.fieldMappings,
          [ImportFormat.NOTES]: ["Notes", "Memo"],
          [ImportFormat.DESCRIPTION]: "Description",
        },
      },
      parseConfig,
      "a-1",
    );
    expect(draftToActivityImport(draft)).toMatchObject({
      comment: "",
      description: "CARD TESCO 3021",
    });
  });

  it("sends the payee as given, apart from the description, and a blank cell as empty", () => {
    const payeeHeaders = [...headers, "Merchant", "Description"];
    const payeeMapping = {
      ...baseMapping,
      fieldMappings: {
        ...baseMapping.fieldMappings,
        [ImportFormat.PAYEE]: "Merchant",
        [ImportFormat.DESCRIPTION]: "Description",
      },
    };
    const [named, blank] = createDraftActivities(
      [
        ["2024-03-15", "WITHDRAWAL", "12.40", "USD", " Cafe  Nero ", "CARD 3021"],
        ["2024-03-15", "WITHDRAWAL", "12.40", "USD", " ", "CARD 3021"],
      ],
      payeeHeaders,
      payeeMapping,
      parseConfig,
      "a-1",
    ).map(draftToActivityImport);

    expect(named).toMatchObject({ payee: " Cafe  Nero ", description: "CARD 3021" });
    expect(blank).toMatchObject({ payee: "", description: "CARD 3021" });
    expect(draftToActivityImport(draftFor(["2024-03-15", "FEE", "1", "USD", "", ""])).payee).toBe(
      undefined,
    );
  });

  it("keeps the statement text as given, also from a fallback column", () => {
    const fallbackHeaders = [...headers, "Memo", "Details"];
    const [draft] = createDraftActivities(
      [["2024-03-15", "WITHDRAWAL", "12.40", "USD", "", "  CARD TESCO  3021 "]],
      fallbackHeaders,
      {
        ...baseMapping,
        fieldMappings: {
          ...baseMapping.fieldMappings,
          [ImportFormat.DESCRIPTION]: ["Memo", "Details"],
        },
      },
      parseConfig,
      "a-1",
    );
    expect(draft.description).toBe("  CARD TESCO  3021 ");
  });
});
