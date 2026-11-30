import { describe, expect, it } from "vitest";
import { ACTIVITY_SUBTYPES, AccountType, ActivityType, ImportFormat } from "@/lib/constants";
import {
  createDraftActivities,
  draftToActivityImport,
  reconcileExpenseReversalBoundary,
} from "./draft-utils";
import { getActivityImportProfileForAccountType } from "./activity-import-profile";
import { applyAssetResolution, buildImportAssetCandidateFromDraft } from "./asset-review-utils";
import type { DraftActivity } from "../context";

const headers = [
  ImportFormat.DATE,
  ImportFormat.ACTIVITY_TYPE,
  ImportFormat.AMOUNT,
  ImportFormat.CURRENCY,
];

const baseMapping = {
  fieldMappings: {
    [ImportFormat.DATE]: ImportFormat.DATE,
    [ImportFormat.ACTIVITY_TYPE]: ImportFormat.ACTIVITY_TYPE,
    [ImportFormat.AMOUNT]: ImportFormat.AMOUNT,
    [ImportFormat.CURRENCY]: ImportFormat.CURRENCY,
  },
  activityMappings: {},
  symbolMappings: {},
  accountMappings: {},
};

const parseConfig = {
  dateFormat: "auto",
  decimalSeparator: "auto",
  thousandsSeparator: "auto",
  defaultCurrency: "USD",
};

function createSingleDraft(row: string[]) {
  const [draft] = createDraftActivities([row], headers, baseMapping, parseConfig, "account-1");
  expect(draft).toBeDefined();
  return draft;
}

function createSingleDraftWithMapping(row: string[], activityMappings: Record<string, string[]>) {
  const [draft] = createDraftActivities(
    [row],
    headers,
    { ...baseMapping, activityMappings },
    parseConfig,
    "account-1",
  );
  expect(draft).toBeDefined();
  return draft;
}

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

describe("createDraftActivities skipped rows", () => {
  it("leaves out rows skipped in mapping and keeps the other rows' indexes", () => {
    const rows = [
      ["2024-03-15", "WITHDRAWAL", "100.00", "USD"],
      ["2024-03-16", "WITHDRAWAL", "200.00", "USD"],
      ["2024-03-17", "WITHDRAWAL", "300.00", "USD"],
    ];

    const drafts = createDraftActivities(
      rows,
      headers,
      baseMapping,
      parseConfig,
      "account-1",
      undefined,
      undefined,
      { skippedRowIndexes: [1] },
    );

    expect(drafts.map((draft) => [draft.rowIndex, draft.amount])).toEqual([
      [0, "100.00"],
      [2, "300.00"],
    ]);
  });
});

describe("createDraftActivities explicit activity mapping", () => {
  it("uses the resolved asset currency for security rows when the CSV has no currency column", () => {
    const [draft] = createDraftActivities(
      [["2026-06-30", "BUY", "KWEB", "10", "28.50", "285.00", "0"]],
      [
        ImportFormat.DATE,
        ImportFormat.ACTIVITY_TYPE,
        ImportFormat.SYMBOL,
        ImportFormat.QUANTITY,
        ImportFormat.UNIT_PRICE,
        ImportFormat.AMOUNT,
        ImportFormat.FEE,
      ],
      {
        ...baseMapping,
        fieldMappings: {
          [ImportFormat.DATE]: ImportFormat.DATE,
          [ImportFormat.ACTIVITY_TYPE]: ImportFormat.ACTIVITY_TYPE,
          [ImportFormat.SYMBOL]: ImportFormat.SYMBOL,
          [ImportFormat.QUANTITY]: ImportFormat.QUANTITY,
          [ImportFormat.UNIT_PRICE]: ImportFormat.UNIT_PRICE,
          [ImportFormat.AMOUNT]: ImportFormat.AMOUNT,
          [ImportFormat.FEE]: ImportFormat.FEE,
        },
        activityMappings: {
          [ActivityType.BUY]: ["BUY"],
        },
      },
      { ...parseConfig, defaultCurrency: "CAD" },
      "account-1",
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
    const [draft] = createDraftActivities(
      [["2026-06-30", "BUY", "VOD.L", "10", "75.00", "750.00", "0"]],
      [
        ImportFormat.DATE,
        ImportFormat.ACTIVITY_TYPE,
        ImportFormat.SYMBOL,
        ImportFormat.QUANTITY,
        ImportFormat.UNIT_PRICE,
        ImportFormat.AMOUNT,
        ImportFormat.FEE,
      ],
      {
        ...baseMapping,
        fieldMappings: {
          [ImportFormat.DATE]: ImportFormat.DATE,
          [ImportFormat.ACTIVITY_TYPE]: ImportFormat.ACTIVITY_TYPE,
          [ImportFormat.SYMBOL]: ImportFormat.SYMBOL,
          [ImportFormat.QUANTITY]: ImportFormat.QUANTITY,
          [ImportFormat.UNIT_PRICE]: ImportFormat.UNIT_PRICE,
          [ImportFormat.AMOUNT]: ImportFormat.AMOUNT,
          [ImportFormat.FEE]: ImportFormat.FEE,
        },
        activityMappings: {
          [ActivityType.BUY]: ["BUY"],
        },
      },
      { ...parseConfig, defaultCurrency: "USD" },
      "account-1",
    );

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
    const [draft] = createDraftActivities(
      [["2026-06-30", "BUY", "KWEB", "10", "28.50", "285.00", "0", "CAD"]],
      [
        ImportFormat.DATE,
        ImportFormat.ACTIVITY_TYPE,
        ImportFormat.SYMBOL,
        ImportFormat.QUANTITY,
        ImportFormat.UNIT_PRICE,
        ImportFormat.AMOUNT,
        ImportFormat.FEE,
        ImportFormat.CURRENCY,
      ],
      {
        ...baseMapping,
        fieldMappings: {
          [ImportFormat.DATE]: ImportFormat.DATE,
          [ImportFormat.ACTIVITY_TYPE]: ImportFormat.ACTIVITY_TYPE,
          [ImportFormat.SYMBOL]: ImportFormat.SYMBOL,
          [ImportFormat.QUANTITY]: ImportFormat.QUANTITY,
          [ImportFormat.UNIT_PRICE]: ImportFormat.UNIT_PRICE,
          [ImportFormat.AMOUNT]: ImportFormat.AMOUNT,
          [ImportFormat.FEE]: ImportFormat.FEE,
          [ImportFormat.CURRENCY]: ImportFormat.CURRENCY,
        },
        activityMappings: {
          [ActivityType.BUY]: ["BUY"],
        },
      },
      { ...parseConfig, defaultCurrency: "CAD" },
      "account-1",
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
    const [draft] = createDraftActivities(
      [["2024-03-15", "BUY", "SHOP.TO", "1", "100", "CAD"]],
      [
        ImportFormat.DATE,
        ImportFormat.ACTIVITY_TYPE,
        ImportFormat.SYMBOL,
        ImportFormat.QUANTITY,
        ImportFormat.UNIT_PRICE,
        ImportFormat.CURRENCY,
      ],
      {
        ...baseMapping,
        fieldMappings: {
          [ImportFormat.DATE]: ImportFormat.DATE,
          [ImportFormat.ACTIVITY_TYPE]: ImportFormat.ACTIVITY_TYPE,
          [ImportFormat.SYMBOL]: ImportFormat.SYMBOL,
          [ImportFormat.QUANTITY]: ImportFormat.QUANTITY,
          [ImportFormat.UNIT_PRICE]: ImportFormat.UNIT_PRICE,
          [ImportFormat.CURRENCY]: ImportFormat.CURRENCY,
        },
        activityMappings: {
          [ActivityType.BUY]: ["BUY"],
        },
        symbolMappings: {
          "SHOP.TO": "SHOP",
        },
        symbolMappingMeta: {
          "SHOP.TO": {
            exchangeMic: "XTSE",
            quoteCcy: "CAD",
            instrumentType: "EQUITY",
            providerId: "YAHOO",
            providerSymbol: "SHOP.TO",
          },
        },
      },
      parseConfig,
      "account-1",
    );

    expect(draft.providerId).toBe("YAHOO");
    expect(draft.providerSymbol).toBe("SHOP.TO");
    expect(draftToActivityImport(draft).providerId).toBe("YAHOO");
    expect(draftToActivityImport(draft).providerSymbol).toBe("SHOP.TO");
  });

  it("falls back to the selected account when a CSV account value is not valid", () => {
    const [draft] = createDraftActivities(
      [["2024-03-15", "DEPOSIT", "1000.00", "USD", "stale-account"]],
      [...headers, ImportFormat.ACCOUNT],
      {
        ...baseMapping,
        fieldMappings: {
          ...baseMapping.fieldMappings,
          [ImportFormat.ACCOUNT]: ImportFormat.ACCOUNT,
        },
      },
      parseConfig,
      "account-1",
      new Set(["account-1"]),
    );

    expect(draft.accountId).toBe("account-1");
  });

  it("keeps a CSV account value when it is a valid account id", () => {
    const [draft] = createDraftActivities(
      [["2024-03-15", "DEPOSIT", "1000.00", "USD", "account-2"]],
      [...headers, ImportFormat.ACCOUNT],
      {
        ...baseMapping,
        fieldMappings: {
          ...baseMapping.fieldMappings,
          [ImportFormat.ACCOUNT]: ImportFormat.ACCOUNT,
        },
      },
      parseConfig,
      "account-1",
      new Set(["account-1", "account-2"]),
    );

    expect(draft.accountId).toBe("account-2");
  });

  it("keeps explicitly mapped withdrawal labels when amount is positive", () => {
    const draft = createSingleDraftWithMapping(["2024-03-15", "WITHDRAWAL", "1000.00", "USD"], {
      [ActivityType.WITHDRAWAL]: ["WITHDRAWAL"],
    });

    expect(draft.activityType).toBe(ActivityType.WITHDRAWAL);
    expect(draft.amount).toBe("1000.00");
  });

  it("keeps explicitly mapped deposit labels when amount is negative", () => {
    const draft = createSingleDraftWithMapping(["2024-03-15", "DEPOSIT", "-1000.00", "USD"], {
      [ActivityType.DEPOSIT]: ["DEPOSIT"],
    });

    expect(draft.activityType).toBe(ActivityType.DEPOSIT);
    expect(draft.amount).toBe("1000.00");
  });

  it("uses a tax column as the cash amount for standalone tax activities", () => {
    const [draft] = createDraftActivities(
      [["2024-03-15", "TAX", "", "USD", "-58.22"]],
      [...headers, ImportFormat.TAX],
      {
        ...baseMapping,
        fieldMappings: {
          ...baseMapping.fieldMappings,
          [ImportFormat.TAX]: ImportFormat.TAX,
        },
        activityMappings: {
          [ActivityType.TAX]: ["TAX"],
        },
      },
      parseConfig,
      "account-1",
    );

    expect(draft.status).toBe("valid");
    expect(draft.activityType).toBe(ActivityType.TAX);
    expect(draft.amount).toBe("58.22");
    expect(draft.tax).toBeUndefined();

    const payload = draftToActivityImport(draft);
    expect(payload.amount).toBe("58.22");
    expect(payload.tax).toBeUndefined();
  });

  it("does not infer transfer direction from sign", () => {
    const draft = createSingleDraftWithMapping(["2024-03-15", "TRANSFER", "-250.00", "USD"], {
      [ActivityType.TRANSFER_IN]: ["TRANSFER"],
    });

    expect(draft.activityType).toBe(ActivityType.TRANSFER_IN);
    expect(draft.amount).toBe("250.00");
  });

  it("infers Wealthsimple cash movement direction from signed amount", () => {
    const drafts = createDraftActivities(
      [
        ["2022-11-01", "TRANSFER", "-1000", "CAD"],
        ["2023-04-04", "TRANSFER_TF", "-500", "CAD"],
        ["2025-01-03", "MoneyMovement", "400", "CAD"],
      ],
      headers,
      {
        ...baseMapping,
        activityMappings: {
          [ActivityType.DEPOSIT]: ["TRANSFER", "TRANSFER_TF", "MoneyMovement"],
        },
      },
      parseConfig,
      "account-1",
    );

    expect(drafts).toHaveLength(3);
    expect(drafts[0].activityType).toBe(ActivityType.WITHDRAWAL);
    expect(drafts[0].amount).toBe("1000");
    expect(drafts[1].activityType).toBe(ActivityType.WITHDRAWAL);
    expect(drafts[1].amount).toBe("500");
    expect(drafts[2].activityType).toBe(ActivityType.DEPOSIT);
    expect(drafts[2].amount).toBe("400");
  });

  it("infers Wealthsimple trade direction from subtype before generic Trade mapping", () => {
    const drafts = createDraftActivities(
      [
        ["2025-08-07", "Trade", "SELL", "AAPL", "-170", "36541.5", "USD"],
        ["2025-08-08", "Trade", "BUY", "AAPL", "10", "-2000", "USD"],
        ["2025-08-09", "Trade", "", "MSFT", "-2", "600", "USD"],
        ["2025-08-10", "Trade", "STO", "AAPL251219C00200000", "1", "500", "USD"],
      ],
      [
        ImportFormat.DATE,
        ImportFormat.ACTIVITY_TYPE,
        ImportFormat.SUBTYPE,
        ImportFormat.SYMBOL,
        ImportFormat.QUANTITY,
        ImportFormat.AMOUNT,
        ImportFormat.CURRENCY,
      ],
      {
        ...baseMapping,
        fieldMappings: {
          [ImportFormat.DATE]: ImportFormat.DATE,
          [ImportFormat.ACTIVITY_TYPE]: ImportFormat.ACTIVITY_TYPE,
          [ImportFormat.SUBTYPE]: ImportFormat.SUBTYPE,
          [ImportFormat.SYMBOL]: ImportFormat.SYMBOL,
          [ImportFormat.QUANTITY]: ImportFormat.QUANTITY,
          [ImportFormat.AMOUNT]: ImportFormat.AMOUNT,
          [ImportFormat.CURRENCY]: ImportFormat.CURRENCY,
        },
        activityMappings: {
          [ActivityType.BUY]: ["Trade", "BUY"],
          [ActivityType.SELL]: ["SELL"],
        },
      },
      parseConfig,
      "account-1",
    );

    expect(drafts).toHaveLength(4);
    expect(drafts[0].activityType).toBe(ActivityType.SELL);
    expect(drafts[0].subtype).toBeUndefined();
    expect(drafts[0].quantity).toBe("170");
    expect(drafts[0].amount).toBe("36541.5");
    expect(drafts[1].activityType).toBe(ActivityType.BUY);
    expect(drafts[1].subtype).toBeUndefined();
    expect(drafts[1].quantity).toBe("10");
    expect(drafts[1].amount).toBe("2000");
    expect(drafts[2].activityType).toBe(ActivityType.SELL);
    expect(drafts[2].quantity).toBe("2");
    expect(drafts[2].amount).toBe("600");
    expect(drafts[3].activityType).toBe(ActivityType.SELL);
    expect(drafts[3].subtype).toBe(ACTIVITY_SUBTYPES.POSITION_OPEN);
    expect(drafts[3].quantity).toBe("1");
    expect(drafts[3].amount).toBe("500");
  });

  it("infers stock short intent from raw activity type aliases", () => {
    const drafts = createDraftActivities(
      [
        ["2024-03-15", "SELL_SHORT", "AAPL", "1", "200", "USD"],
        ["2024-03-16", "BUY_TO_COVER", "AAPL", "1", "180", "USD"],
      ],
      [
        ImportFormat.DATE,
        ImportFormat.ACTIVITY_TYPE,
        ImportFormat.SYMBOL,
        ImportFormat.QUANTITY,
        ImportFormat.UNIT_PRICE,
        ImportFormat.CURRENCY,
      ],
      {
        ...baseMapping,
        fieldMappings: {
          [ImportFormat.DATE]: ImportFormat.DATE,
          [ImportFormat.ACTIVITY_TYPE]: ImportFormat.ACTIVITY_TYPE,
          [ImportFormat.SYMBOL]: ImportFormat.SYMBOL,
          [ImportFormat.QUANTITY]: ImportFormat.QUANTITY,
          [ImportFormat.UNIT_PRICE]: ImportFormat.UNIT_PRICE,
          [ImportFormat.CURRENCY]: ImportFormat.CURRENCY,
        },
      },
      parseConfig,
      "account-1",
    );

    expect(drafts).toHaveLength(2);
    expect(drafts[0].activityType).toBe(ActivityType.SELL);
    expect(drafts[0].subtype).toBe(ACTIVITY_SUBTYPES.POSITION_OPEN);
    expect(drafts[1].activityType).toBe(ActivityType.BUY);
    expect(drafts[1].subtype).toBe(ACTIVITY_SUBTYPES.POSITION_CLOSE);
  });

  it("preserves raw stock short intent when mapped subtype column is blank", () => {
    const drafts = createDraftActivities(
      [
        ["2024-03-15", "SELL_SHORT", "AAPL", "1", "200", "USD", ""],
        ["2024-03-16", "BUY_TO_COVER", "AAPL", "1", "180", "USD", "   "],
      ],
      [
        ImportFormat.DATE,
        ImportFormat.ACTIVITY_TYPE,
        ImportFormat.SYMBOL,
        ImportFormat.QUANTITY,
        ImportFormat.UNIT_PRICE,
        ImportFormat.CURRENCY,
        ImportFormat.SUBTYPE,
      ],
      {
        ...baseMapping,
        fieldMappings: {
          [ImportFormat.DATE]: ImportFormat.DATE,
          [ImportFormat.ACTIVITY_TYPE]: ImportFormat.ACTIVITY_TYPE,
          [ImportFormat.SYMBOL]: ImportFormat.SYMBOL,
          [ImportFormat.QUANTITY]: ImportFormat.QUANTITY,
          [ImportFormat.UNIT_PRICE]: ImportFormat.UNIT_PRICE,
          [ImportFormat.CURRENCY]: ImportFormat.CURRENCY,
          [ImportFormat.SUBTYPE]: ImportFormat.SUBTYPE,
        },
      },
      parseConfig,
      "account-1",
    );

    expect(drafts).toHaveLength(2);
    expect(drafts[0].activityType).toBe(ActivityType.SELL);
    expect(drafts[0].subtype).toBe(ACTIVITY_SUBTYPES.POSITION_OPEN);
    expect(drafts[1].activityType).toBe(ActivityType.BUY);
    expect(drafts[1].subtype).toBe(ACTIVITY_SUBTYPES.POSITION_CLOSE);
  });

  it("infers Wealthsimple FxExchange transfer direction from signed amount", () => {
    const drafts = createDraftActivities(
      [
        ["2026-01-07", "FxExchange", "32.93", "CAD"],
        ["2026-01-07", "FxExchange", "-24.33", "USD"],
      ],
      headers,
      {
        ...baseMapping,
        activityMappings: {
          [ActivityType.TRANSFER_IN]: ["FxExchange"],
        },
      },
      parseConfig,
      "account-1",
    );

    expect(drafts).toHaveLength(2);
    expect(drafts[0].activityType).toBe(ActivityType.TRANSFER_IN);
    expect(drafts[0].amount).toBe("32.93");
    expect(drafts[0].subtype).toBe("FXEXCHANGE");
    expect(drafts[0].isExternal).toBe(false);
    expect(drafts[1].activityType).toBe(ActivityType.TRANSFER_OUT);
    expect(drafts[1].amount).toBe("24.33");
    expect(drafts[1].subtype).toBe("FXEXCHANGE");
    expect(drafts[1].isExternal).toBe(false);
    expect(draftToActivityImport(drafts[0]).subtype).toBe("FXEXCHANGE");
    expect(draftToActivityImport(drafts[1]).subtype).toBe("FXEXCHANGE");
  });

  it("infers Wealthsimple internal security transfer direction from signed quantity", () => {
    const drafts = createDraftActivities(
      [
        ["2025-03-02", "InternalSecurityTransfer", "MSFT", "10.0172", "3976.728228", "USD"],
        ["2023-02-20", "InternalSecurityTransfer", "MSFT", "-10", "-2580.6", "USD"],
      ],
      [
        ImportFormat.DATE,
        ImportFormat.ACTIVITY_TYPE,
        ImportFormat.SYMBOL,
        ImportFormat.QUANTITY,
        ImportFormat.AMOUNT,
        ImportFormat.CURRENCY,
      ],
      {
        ...baseMapping,
        fieldMappings: {
          [ImportFormat.DATE]: ImportFormat.DATE,
          [ImportFormat.ACTIVITY_TYPE]: ImportFormat.ACTIVITY_TYPE,
          [ImportFormat.SYMBOL]: ImportFormat.SYMBOL,
          [ImportFormat.QUANTITY]: ImportFormat.QUANTITY,
          [ImportFormat.AMOUNT]: ImportFormat.AMOUNT,
          [ImportFormat.CURRENCY]: ImportFormat.CURRENCY,
        },
        activityMappings: {
          [ActivityType.TRANSFER_OUT]: ["InternalSecurityTransfer"],
        },
      },
      parseConfig,
      "account-1",
    );

    expect(drafts).toHaveLength(2);
    expect(drafts[0].activityType).toBe(ActivityType.TRANSFER_IN);
    expect(drafts[0].quantity).toBe("10.0172");
    expect(drafts[0].amount).toBe("3976.728228");
    expect(drafts[0].isExternal).toBe(false);
    expect(drafts[1].activityType).toBe(ActivityType.TRANSFER_OUT);
    expect(drafts[1].quantity).toBe("10");
    expect(drafts[1].amount).toBe("2580.6");
    expect(drafts[1].isExternal).toBe(false);
  });

  it("does not serialize stale external flags for activities without boundary semantics", () => {
    const draft = createSingleDraftWithMapping(["2024-03-15", "TRANSFER", "250.00", "USD"], {
      [ActivityType.TRANSFER_IN]: ["TRANSFER"],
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
    const [draft] = createDraftActivities(
      [["2024-03-15", "CREDIT", "100.00", "USD"]],
      headers,
      { ...baseMapping, activityMappings: { [ActivityType.CREDIT]: ["CREDIT"] } },
      parseConfig,
      "account-1",
      undefined,
      new Map([["account-1", AccountType.CASH]]),
    );
    expect(draft.activityType).toBe(ActivityType.CREDIT);
    expect(draft.subtype).toBeUndefined();
    const imported = draftToActivityImport(draft);
    expect(imported.activityType).toBe(ActivityType.CREDIT);
    expect(imported.subtype).toBeUndefined();
    expect(imported.isExternal).toBeUndefined();
  });

  it("infers external boundaries from unambiguous cash-account reversal labels", () => {
    const labels = ["MERCHANT REFUND", "CASH BACK", "REIMBURSEMENT"];
    const drafts = createDraftActivities(
      labels.map((label) => ["2024-03-15", label, "25.00", "USD"]),
      headers,
      {
        ...baseMapping,
        activityMappings: { [ActivityType.CREDIT]: labels },
      },
      parseConfig,
      "account-1",
      undefined,
      new Map([["account-1", AccountType.CASH]]),
    );

    expect(drafts.map((draft) => draft.subtype)).toEqual([
      ACTIVITY_SUBTYPES.REFUND,
      ACTIVITY_SUBTYPES.REBATE,
      ACTIVITY_SUBTYPES.REIMBURSEMENT,
    ]);
    expect(drafts.every((draft) => draft.isExternal === true)).toBe(true);
    expect(drafts.every((draft) => draft.boundaryInference === "expense-reversal")).toBe(true);
    expect(drafts.every((draft) => draftToActivityImport(draft).isExternal === true)).toBe(true);
  });

  it("keeps ambiguous cash-account refund and rebate labels internal by default", () => {
    const labels = ["REFUND", "REBATE"];
    const drafts = createDraftActivities(
      labels.map((label) => ["2024-03-15", label, "25.00", "USD"]),
      headers,
      {
        ...baseMapping,
        activityMappings: { [ActivityType.CREDIT]: labels },
      },
      parseConfig,
      "account-1",
      undefined,
      new Map([["account-1", AccountType.CASH]]),
    );

    expect(drafts.map((draft) => draft.subtype)).toEqual([
      ACTIVITY_SUBTYPES.REFUND,
      ACTIVITY_SUBTYPES.REBATE,
    ]);
    expect(drafts.every((draft) => draft.isExternal === undefined)).toBe(true);
  });

  it("shows the BONUS default and preserves an explicit false import override", () => {
    const [draft] = createDraftActivities(
      [["2024-03-15", "CREDIT", "25.00", "USD", "BONUS"]],
      [...headers, ImportFormat.SUBTYPE],
      {
        ...baseMapping,
        fieldMappings: {
          ...baseMapping.fieldMappings,
          [ImportFormat.SUBTYPE]: ImportFormat.SUBTYPE,
        },
        activityMappings: { [ActivityType.CREDIT]: ["CREDIT"] },
      },
      parseConfig,
      "account-1",
      undefined,
      new Map([["account-1", AccountType.CASH]]),
    );

    expect(draft.subtype).toBe(ACTIVITY_SUBTYPES.BONUS);
    expect(draft.isExternal).toBe(true);
    expect(draftToActivityImport({ ...draft, isExternal: false }).isExternal).toBe(false);
  });

  it("serializes an explicit boundary for any credit subtype", () => {
    const draft = createSingleDraftWithMapping(["2024-03-15", "CREDIT", "25.00", "USD"], {
      [ActivityType.CREDIT]: ["CREDIT"],
    });

    expect(draftToActivityImport({ ...draft, isExternal: true }).isExternal).toBe(true);
  });

  it("keeps the same refund internal when imported into a securities account", () => {
    const [draft] = createDraftActivities(
      [["2024-03-15", "REFUND", "25.00", "USD"]],
      headers,
      {
        ...baseMapping,
        activityMappings: { [ActivityType.CREDIT]: ["REFUND"] },
      },
      parseConfig,
      "account-1",
      undefined,
      new Map([["account-1", AccountType.SECURITIES]]),
    );

    expect(draft.subtype).toBe(ACTIVITY_SUBTYPES.REFUND);
    expect(draft.isExternal).toBeUndefined();
    expect(draftToActivityImport(draft).isExternal).toBeUndefined();
  });

  it("accepts a positive split ratio from the amount column", () => {
    const [draft] = createDraftActivities(
      [["2024-05-15", "SPLIT", "NVDA", "3", "USD"]],
      [
        ImportFormat.DATE,
        ImportFormat.ACTIVITY_TYPE,
        ImportFormat.SYMBOL,
        ImportFormat.AMOUNT,
        ImportFormat.CURRENCY,
      ],
      {
        ...baseMapping,
        fieldMappings: {
          [ImportFormat.DATE]: ImportFormat.DATE,
          [ImportFormat.ACTIVITY_TYPE]: ImportFormat.ACTIVITY_TYPE,
          [ImportFormat.SYMBOL]: ImportFormat.SYMBOL,
          [ImportFormat.AMOUNT]: ImportFormat.AMOUNT,
          [ImportFormat.CURRENCY]: ImportFormat.CURRENCY,
        },
        activityMappings: { [ActivityType.SPLIT]: ["SPLIT"] },
      },
      parseConfig,
      "account-1",
    );

    expect(draft.status).toBe("valid");
    expect(draft.amount).toBe("3");
    expect(draft.errors).toEqual({});
  });

  it("keeps Wealthsimple split rows in review when the ratio amount is blank", () => {
    const [draft] = createDraftActivities(
      [["2020-08-31", "SPLIT", "AAPL", "3", "", ""]],
      [
        ImportFormat.DATE,
        ImportFormat.ACTIVITY_TYPE,
        ImportFormat.SYMBOL,
        ImportFormat.QUANTITY,
        ImportFormat.AMOUNT,
        ImportFormat.CURRENCY,
      ],
      {
        ...baseMapping,
        fieldMappings: {
          [ImportFormat.DATE]: ImportFormat.DATE,
          [ImportFormat.ACTIVITY_TYPE]: ImportFormat.ACTIVITY_TYPE,
          [ImportFormat.SYMBOL]: ImportFormat.SYMBOL,
          [ImportFormat.QUANTITY]: ImportFormat.QUANTITY,
          [ImportFormat.AMOUNT]: ImportFormat.AMOUNT,
          [ImportFormat.CURRENCY]: ImportFormat.CURRENCY,
        },
        activityMappings: { [ActivityType.SPLIT]: ["SPLIT"] },
      },
      parseConfig,
      "account-1",
    );

    expect(draft.activityType).toBe(ActivityType.SPLIT);
    expect(draft.quantity).toBe("3");
    expect(draft.amount).toBeUndefined();
    expect(draft.status).toBe("error");
    expect(draft.errors.amount).toEqual(["Amount (split ratio) must be greater than 0"]);
  });

  it("rejects zero split ratios", () => {
    const [draft] = createDraftActivities(
      [["2024-05-15", "SPLIT", "NVDA", "0", "USD"]],
      [
        ImportFormat.DATE,
        ImportFormat.ACTIVITY_TYPE,
        ImportFormat.SYMBOL,
        ImportFormat.AMOUNT,
        ImportFormat.CURRENCY,
      ],
      {
        ...baseMapping,
        fieldMappings: {
          [ImportFormat.DATE]: ImportFormat.DATE,
          [ImportFormat.ACTIVITY_TYPE]: ImportFormat.ACTIVITY_TYPE,
          [ImportFormat.SYMBOL]: ImportFormat.SYMBOL,
          [ImportFormat.AMOUNT]: ImportFormat.AMOUNT,
          [ImportFormat.CURRENCY]: ImportFormat.CURRENCY,
        },
        activityMappings: { [ActivityType.SPLIT]: ["SPLIT"] },
      },
      parseConfig,
      "account-1",
    );

    expect(draft.status).toBe("error");
    expect(draft.errors.amount).toEqual(["Amount (split ratio) must be greater than 0"]);
  });

  it("marks rows as invalid until the activity type is explicitly mapped", () => {
    const draft = createSingleDraft(["2024-03-15", "WITHDRAWAL", "1000.00", "USD"]);

    expect(draft.activityType).toBeUndefined();
    expect(draft.status).toBe("error");
    expect(draft.errors.activityType).toContain("Activity type is required");
  });

  it("accepts dividend in kind with amount instead of unit price", () => {
    const [draft] = createDraftActivities(
      [["2024-03-15", "DIVIDEND", "AAPL", "2", "100", "USD", ACTIVITY_SUBTYPES.DIVIDEND_IN_KIND]],
      [
        ImportFormat.DATE,
        ImportFormat.ACTIVITY_TYPE,
        ImportFormat.SYMBOL,
        ImportFormat.QUANTITY,
        ImportFormat.AMOUNT,
        ImportFormat.CURRENCY,
        ImportFormat.SUBTYPE,
      ],
      {
        ...baseMapping,
        fieldMappings: {
          [ImportFormat.DATE]: ImportFormat.DATE,
          [ImportFormat.ACTIVITY_TYPE]: ImportFormat.ACTIVITY_TYPE,
          [ImportFormat.SYMBOL]: ImportFormat.SYMBOL,
          [ImportFormat.QUANTITY]: ImportFormat.QUANTITY,
          [ImportFormat.AMOUNT]: ImportFormat.AMOUNT,
          [ImportFormat.CURRENCY]: ImportFormat.CURRENCY,
          [ImportFormat.SUBTYPE]: ImportFormat.SUBTYPE,
        },
        activityMappings: { [ActivityType.DIVIDEND]: ["DIVIDEND"] },
      },
      parseConfig,
      "account-1",
    );

    expect(draft.errors).toEqual({});
    expect(draft.status).toBe("valid");
  });

  it("keeps mismatched known subtype labels as inert metadata", () => {
    const [draft] = createDraftActivities(
      [["2024-03-15", "DIVIDEND", "AAPL", "100", "USD", ACTIVITY_SUBTYPES.STAKING_REWARD]],
      [
        ImportFormat.DATE,
        ImportFormat.ACTIVITY_TYPE,
        ImportFormat.SYMBOL,
        ImportFormat.AMOUNT,
        ImportFormat.CURRENCY,
        ImportFormat.SUBTYPE,
      ],
      {
        ...baseMapping,
        fieldMappings: {
          [ImportFormat.DATE]: ImportFormat.DATE,
          [ImportFormat.ACTIVITY_TYPE]: ImportFormat.ACTIVITY_TYPE,
          [ImportFormat.SYMBOL]: ImportFormat.SYMBOL,
          [ImportFormat.AMOUNT]: ImportFormat.AMOUNT,
          [ImportFormat.CURRENCY]: ImportFormat.CURRENCY,
          [ImportFormat.SUBTYPE]: ImportFormat.SUBTYPE,
        },
        activityMappings: { [ActivityType.DIVIDEND]: ["DIVIDEND"] },
      },
      parseConfig,
      "account-1",
    );

    expect(draft.status).toBe("valid");
    expect(draft.errors.subtype).toBeUndefined();
    expect(draft.subtype).toBe(ACTIVITY_SUBTYPES.STAKING_REWARD);
    expect(draftToActivityImport(draft).subtype).toBe(ACTIVITY_SUBTYPES.STAKING_REWARD);
  });

  it("preserves unknown provider subtype labels without separator normalization", () => {
    const providerSubtype = "Broker Label-Test";
    const [draft] = createDraftActivities(
      [["2024-03-15", "DIVIDEND", "AAPL", "100", "USD", providerSubtype]],
      [
        ImportFormat.DATE,
        ImportFormat.ACTIVITY_TYPE,
        ImportFormat.SYMBOL,
        ImportFormat.AMOUNT,
        ImportFormat.CURRENCY,
        ImportFormat.SUBTYPE,
      ],
      {
        ...baseMapping,
        fieldMappings: {
          [ImportFormat.DATE]: ImportFormat.DATE,
          [ImportFormat.ACTIVITY_TYPE]: ImportFormat.ACTIVITY_TYPE,
          [ImportFormat.SYMBOL]: ImportFormat.SYMBOL,
          [ImportFormat.AMOUNT]: ImportFormat.AMOUNT,
          [ImportFormat.CURRENCY]: ImportFormat.CURRENCY,
          [ImportFormat.SUBTYPE]: ImportFormat.SUBTYPE,
        },
        activityMappings: { [ActivityType.DIVIDEND]: ["DIVIDEND"] },
      },
      parseConfig,
      "account-1",
    );

    expect(draft.status).toBe("valid");
    expect(draft.errors.subtype).toBeUndefined();
    expect(draft.subtype).toBe(providerSubtype);
    expect(draftToActivityImport(draft).subtype).toBe(providerSubtype);
  });

  it("clears broker subtype labels that mirror the activity type", () => {
    const [draft] = createDraftActivities(
      [["2024-03-15", "DIVIDEND", "AAPL", "100", "USD", "DIVIDEND"]],
      [
        ImportFormat.DATE,
        ImportFormat.ACTIVITY_TYPE,
        ImportFormat.SYMBOL,
        ImportFormat.AMOUNT,
        ImportFormat.CURRENCY,
        ImportFormat.SUBTYPE,
      ],
      {
        ...baseMapping,
        fieldMappings: {
          [ImportFormat.DATE]: ImportFormat.DATE,
          [ImportFormat.ACTIVITY_TYPE]: ImportFormat.ACTIVITY_TYPE,
          [ImportFormat.SYMBOL]: ImportFormat.SYMBOL,
          [ImportFormat.AMOUNT]: ImportFormat.AMOUNT,
          [ImportFormat.CURRENCY]: ImportFormat.CURRENCY,
          [ImportFormat.SUBTYPE]: ImportFormat.SUBTYPE,
        },
        activityMappings: { [ActivityType.DIVIDEND]: ["DIVIDEND"] },
      },
      parseConfig,
      "account-1",
    );

    expect(draft.status).toBe("valid");
    expect(draft.subtype).toBeUndefined();
    expect(draftToActivityImport(draft).subtype).toBeUndefined();
  });

  it("canonicalizes position intent subtype aliases without treating them as errors", () => {
    const [draft] = createDraftActivities(
      [["2024-03-15", "BUY", "AAPL251219C00200000", "1", "5", "USD", "BUY_TO_OPEN"]],
      [
        ImportFormat.DATE,
        ImportFormat.ACTIVITY_TYPE,
        ImportFormat.SYMBOL,
        ImportFormat.QUANTITY,
        ImportFormat.UNIT_PRICE,
        ImportFormat.CURRENCY,
        ImportFormat.SUBTYPE,
      ],
      {
        ...baseMapping,
        fieldMappings: {
          [ImportFormat.DATE]: ImportFormat.DATE,
          [ImportFormat.ACTIVITY_TYPE]: ImportFormat.ACTIVITY_TYPE,
          [ImportFormat.SYMBOL]: ImportFormat.SYMBOL,
          [ImportFormat.QUANTITY]: ImportFormat.QUANTITY,
          [ImportFormat.UNIT_PRICE]: ImportFormat.UNIT_PRICE,
          [ImportFormat.CURRENCY]: ImportFormat.CURRENCY,
          [ImportFormat.SUBTYPE]: ImportFormat.SUBTYPE,
        },
        activityMappings: { [ActivityType.BUY]: ["BUY"] },
      },
      parseConfig,
      "account-1",
    );

    expect(draft.status).toBe("valid");
    expect(draft.errors.subtype).toBeUndefined();
    expect(draft.subtype).toBe(ACTIVITY_SUBTYPES.POSITION_OPEN);
    expect(draftToActivityImport(draft).subtype).toBe(ACTIVITY_SUBTYPES.POSITION_OPEN);
  });

  it("canonicalizes stock short subtype aliases", () => {
    const [draft] = createDraftActivities(
      [["2024-03-15", "SELL", "AAPL", "1", "200", "USD", "SELL_SHORT"]],
      [
        ImportFormat.DATE,
        ImportFormat.ACTIVITY_TYPE,
        ImportFormat.SYMBOL,
        ImportFormat.QUANTITY,
        ImportFormat.UNIT_PRICE,
        ImportFormat.CURRENCY,
        ImportFormat.SUBTYPE,
      ],
      {
        ...baseMapping,
        fieldMappings: {
          [ImportFormat.DATE]: ImportFormat.DATE,
          [ImportFormat.ACTIVITY_TYPE]: ImportFormat.ACTIVITY_TYPE,
          [ImportFormat.SYMBOL]: ImportFormat.SYMBOL,
          [ImportFormat.QUANTITY]: ImportFormat.QUANTITY,
          [ImportFormat.UNIT_PRICE]: ImportFormat.UNIT_PRICE,
          [ImportFormat.CURRENCY]: ImportFormat.CURRENCY,
          [ImportFormat.SUBTYPE]: ImportFormat.SUBTYPE,
        },
        activityMappings: { [ActivityType.SELL]: ["SELL"] },
      },
      parseConfig,
      "account-1",
    );

    expect(draft.status).toBe("valid");
    expect(draft.subtype).toBe(ACTIVITY_SUBTYPES.POSITION_OPEN);
    expect(draftToActivityImport(draft).subtype).toBe(ACTIVITY_SUBTYPES.POSITION_OPEN);
  });

  it("rejects investment activities for credit card imports", () => {
    const [draft] = createDraftActivities(
      [["2024-03-15", "BUY", "1000.00", "USD"]],
      headers,
      {
        ...baseMapping,
        activityMappings: {
          [ActivityType.BUY]: ["BUY"],
        },
      },
      parseConfig,
      "card-1",
      new Set(["card-1"]),
      new Map([["card-1", AccountType.CREDIT_CARD]]),
    );

    expect(draft.status).toBe("error");
    expect(draft.errors.activityType).toContain(
      "Credit card imports only support charges, payments, transfers out, refunds, fees, and interest",
    );
  });

  it("accepts charges for credit card imports", () => {
    const [draft] = createDraftActivities(
      [["2024-03-15", "CHARGE", "1000.00", "USD"]],
      headers,
      {
        ...baseMapping,
        activityMappings: {
          [ActivityType.WITHDRAWAL]: ["CHARGE"],
        },
      },
      parseConfig,
      "card-1",
      new Set(["card-1"]),
      new Map([["card-1", AccountType.CREDIT_CARD]]),
    );

    expect(draft.activityType).toBe(ActivityType.WITHDRAWAL);
    expect(draft.errors.activityType).toBeUndefined();
  });

  it("ignores stale investment columns for transaction import profiles", () => {
    const [draft] = createDraftActivities(
      [["2024-03-15", "PURCHASE", "Starbucks", "1", "1000.00", "USD"]],
      [
        ImportFormat.DATE,
        ImportFormat.ACTIVITY_TYPE,
        ImportFormat.SYMBOL,
        ImportFormat.QUANTITY,
        ImportFormat.AMOUNT,
        ImportFormat.CURRENCY,
      ],
      {
        ...baseMapping,
        fieldMappings: {
          [ImportFormat.DATE]: ImportFormat.DATE,
          [ImportFormat.ACTIVITY_TYPE]: ImportFormat.ACTIVITY_TYPE,
          [ImportFormat.SYMBOL]: ImportFormat.SYMBOL,
          [ImportFormat.QUANTITY]: ImportFormat.QUANTITY,
          [ImportFormat.AMOUNT]: ImportFormat.AMOUNT,
          [ImportFormat.CURRENCY]: ImportFormat.CURRENCY,
        },
        activityMappings: {
          [ActivityType.WITHDRAWAL]: ["PURCHASE"],
        },
      },
      parseConfig,
      "card-1",
      new Set(["card-1"]),
      new Map([["card-1", AccountType.CREDIT_CARD]]),
      { importProfile: getActivityImportProfileForAccountType(AccountType.CREDIT_CARD) },
    );

    expect(draft.activityType).toBe(ActivityType.WITHDRAWAL);
    expect(draft.symbol).toBeUndefined();
    expect(draft.quantity).toBeUndefined();
    expect(draft.assetCandidateKey).toBeUndefined();
    expect(draft.amount).toBe("1000.00");
    expect(draft.status).toBe("valid");
  });
});

describe("createDraftActivities ISIN fallback for a name in Symbol", () => {
  const fundHeaders = ["Date", "Type", "Name", "ISIN", "Quantity", "Price"];
  const fundMapping = {
    fieldMappings: {
      [ImportFormat.DATE]: "Date",
      [ImportFormat.ACTIVITY_TYPE]: "Type",
      [ImportFormat.SYMBOL]: "Name",
      [ImportFormat.ISIN]: "ISIN",
      [ImportFormat.QUANTITY]: "Quantity",
      [ImportFormat.UNIT_PRICE]: "Price",
    },
    activityMappings: { [ActivityType.BUY]: ["buy"] },
    symbolMappings: {} as Record<string, string>,
    accountMappings: {},
  };
  const fund = "PARAG PARIKH FLEXI CAP FUND - DIRECT PLAN";

  function draftFor(row: string[], symbolMappings: Record<string, string> = {}) {
    const [draft] = createDraftActivities(
      [row],
      fundHeaders,
      { ...fundMapping, symbolMappings },
      { ...parseConfig, defaultCurrency: "INR" },
      "account-1",
    );
    expect(draft).toBeDefined();
    return draft;
  }

  it("resolves by the valid ISIN and keeps the name", () => {
    const draft = draftFor(["2026-10-01", "buy", fund, "INF879O01027", "10", "90"]);

    expect(draft.symbol).toBe("INF879O01027");
    expect(draft.symbolName).toBe(fund);
    expect(draft.isin).toBe("INF879O01027");
    expect(draft.assetCandidateKey).toContain("INF879O01027");
    expect(draft.assetCandidateKey).not.toContain(fund);
  });

  it("lets a symbol mapping win over the ISIN", () => {
    const draft = draftFor(["2026-10-01", "buy", fund, "INF879O01027", "10", "90"], {
      [fund]: "0P0000XVAA.BO",
    });

    expect(draft.symbol).toBe("0P0000XVAA.BO");
    expect(draft.symbolName).toBeUndefined();
  });

  it.each([ActivityType.TRANSFER_IN, ActivityType.TRANSFER_OUT])(
    "sends only security transfers with a quantity or price to asset review for %s",
    (activityType) => {
      const [stock, fundTransfer, cash, incomplete] = createDraftActivities(
        [
          ["2026-10-01", activityType, "MSFT", "", "0.692", ""],
          ["2026-10-02", activityType, fund, "INF879O01027", "", "90"],
          ["2026-10-03", activityType, "CASH:USD", "", "1", ""],
          ["2026-10-04", activityType, "AAPL", "", "0", "0"],
        ],
        fundHeaders,
        { ...fundMapping, activityMappings: { [activityType]: [activityType] } },
        parseConfig,
        "account-1",
      );

      expect(buildImportAssetCandidateFromDraft(stock)?.symbol).toBe("MSFT");
      expect(buildImportAssetCandidateFromDraft(fundTransfer)?.symbol).toBe("INF879O01027");
      expect(buildImportAssetCandidateFromDraft(cash)).toBeNull();
      expect(buildImportAssetCandidateFromDraft(incomplete)).toBeNull();
      expect(incomplete.symbol).toBe("AAPL");
    },
  );

  it.each([ActivityType.DIVIDEND, ActivityType.ADJUSTMENT])(
    "keeps cash and placeholder symbols out of asset resolution for %s",
    (activityType) => {
      for (const symbol of ["$CASH-USD", "----"]) {
        const [draft] = createDraftActivities(
          [["2026-10-01", activityType, symbol, "US0378331005", "1", "10"]],
          fundHeaders,
          { ...fundMapping, activityMappings: { [activityType]: [activityType] } },
          parseConfig,
          "account-1",
        );

        expect(buildImportAssetCandidateFromDraft(draft)).toBeNull();
        expect(draft.symbol).toBe(symbol);
        expect(draft.symbolName).toBeUndefined();
      }
    },
  );

  it("keeps a Symbol's instrument prefix when it resolves by the ISIN", () => {
    const draft = draftFor([
      "2026-10-01",
      "buy",
      "bond:Example Treasury Note",
      "US912810TH14",
      "1",
      "100",
    ]);

    expect(draft.symbol).toBe("US912810TH14");
    expect(draft.instrumentType).toBe("BOND");
    expect(draft.symbolName).toBe("Example Treasury Note");
  });

  it("keeps a valid Symbol and a name with an invalid ISIN", () => {
    expect(draftFor(["2026-10-01", "buy", "AAPL", "US0378331005", "1", "200"]).symbol).toBe("AAPL");

    const invalid = draftFor(["2026-10-01", "buy", fund, "INF879O01028", "10", "90"]);
    expect(invalid.symbol).toBe(fund);
    expect(invalid.symbolName).toBeUndefined();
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
