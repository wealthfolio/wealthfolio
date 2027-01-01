import { createInstance } from "i18next";
import { describe, expect, it } from "vitest";
import en from "@/i18n/locales/en/activity.json";

import type { InterpretedActivity } from "@/lib/types";
import { draftToActivityImport, validateDraft } from "./draft-utils";
import { formatDraftErrors } from "./draft-validation-messages";
import {
  buildInterpretStatementRequest,
  draftsFromStatement,
  type StatementDraftContext,
} from "./statement-drafts";

function activity(overrides: Partial<InterpretedActivity>): InterpretedActivity {
  return {
    sourceRow: 0,
    lineNumber: 1,
    date: "2026-01-15T05:00:00.000Z",
    activityType: "DEPOSIT",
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
    amount: "100",
    fee: null,
    tax: null,
    fxRate: null,
    currency: null,
    accountId: null,
    description: null,
    payee: null,
    comment: null,
    isExternal: null,
    sourceRecordId: null,
    ...overrides,
  };
}

const context: StatementDraftContext = {
  parsedRows: [["2026-01-15", "Refund", "Reimbursement", "100", "Joint"]],
  headers: ["Date", "Type", "Subtype", "Amount", "Account"],
  fieldMappings: { date: "Date", activityType: "Type", subtype: "Subtype", amount: "Amount" },
  accountMappings: { joint: "acct-joint" },
  defaultCurrency: "CAD",
  defaultAccountId: "acct-default",
  validAccountIds: new Set(["acct-default", "acct-joint", "acct-cash"]),
  accountTypeById: new Map([
    ["acct-default", "SECURITIES"],
    ["acct-joint", "SECURITIES"],
    ["acct-cash", "CASH"],
  ]),
};

const draftFor = (row: Partial<InterpretedActivity>, overrides?: Partial<StatementDraftContext>) =>
  draftsFromStatement(
    { activities: [activity(row)], diagnostics: [] },
    { ...context, ...overrides },
  )[0];

describe("draftsFromStatement", () => {
  it("keeps the statement text, the payee and the notes apart, blank ones as empty", () => {
    const named = draftToActivityImport(
      draftFor({ description: " CARD 3021 ", payee: "Cafe Nero", comment: "Weekly shop" }),
    );
    expect(named).toMatchObject({
      description: " CARD 3021 ",
      payee: "Cafe Nero",
      comment: "Weekly shop",
    });

    const blank = draftToActivityImport(draftFor({ description: "", payee: "", comment: "" }));
    expect(blank).toMatchObject({ description: "", payee: "", comment: "" });

    const none = draftToActivityImport(draftFor({}));
    expect(none.description).toBeUndefined();
    expect(none.payee).toBeUndefined();
  });

  it("keeps the source row and turns nulls into missing fields", () => {
    const draft = draftFor({});
    expect(draft.rowIndex).toBe(0);
    expect(draft.rawRow).toEqual(context.parsedRows[0]);
    expect(draft.activityDate).toBe("2026-01-15T05:00:00.000Z");
    expect(draft.amount).toBe("100");
    expect(draft.quantity).toBeUndefined();
    expect(draft.symbol).toBeUndefined();
    expect(draft.isEdited).toBe(false);
  });

  it("defaults the currency only when the file gives none", () => {
    expect(draftFor({})).toMatchObject({ currency: "CAD", currencySource: "default" });
    expect(draftFor({ currency: "USD" })).toMatchObject({ currency: "USD", currencySource: "csv" });
  });

  it("resolves accounts by mapping, lower-case mapping, valid id, then the default", () => {
    expect(draftFor({ accountId: "Joint" }).accountId).toBe("acct-joint");
    expect(draftFor({ accountId: "acct-cash" }).accountId).toBe("acct-cash");
    expect(draftFor({ accountId: "Unknown" }).accountId).toBe("acct-default");
    expect(draftFor({}).accountId).toBe("acct-default");
    expect(draftFor({}, { accountMappings: { "": "acct-cash" } }).accountId).toBe("acct-cash");
  });

  it("keeps the interpreter's transfer boundary", () => {
    expect(draftFor({ activityType: "TRANSFER_IN", isExternal: false }).isExternal).toBe(false);
    expect(draftFor({ activityType: "TRANSFER_OUT", isExternal: true }).isExternal).toBe(true);
  });

  it("infers a credit's boundary from the resolved account", () => {
    const credit = { activityType: "CREDIT", subtype: "REIMBURSEMENT" };
    expect(draftFor(credit)).toMatchObject({
      isExternal: undefined,
      boundaryInference: "expense-reversal",
    });
    expect(draftFor({ ...credit, accountId: "acct-cash" })).toMatchObject({
      accountId: "acct-cash",
      isExternal: true,
      boundaryInference: "expense-reversal",
    });
  });

  it("builds an asset candidate key from the row's currency", () => {
    const draft = draftFor({
      activityType: "BUY",
      symbol: "AAPL",
      quantity: "1",
      unitPrice: "150",
      currency: "USD",
    });
    expect(draft.assetCandidateKey).toBeTruthy();
    expect(draftFor({ activityType: "DEPOSIT" }).assetCandidateKey).toBeUndefined();
  });

  it("validates each draft", () => {
    expect(draftFor({ activityType: null }).status).toBe("error");
    expect(draftFor({}).status).toBe("valid");
  });

  it("keeps the statement's own id for the row", () => {
    expect(draftFor({ sourceRecordId: "ofx:bank:1:2:3" }).sourceRecordId).toBe("ofx:bank:1:2:3");
    expect(draftFor({}).sourceRecordId).toBeUndefined();
  });

  it("makes a correction record a review error that stays after an edit", () => {
    const [original, correction] = draftsFromStatement(
      {
        activities: [
          activity({ sourceRow: 0, sourceRecordId: "ofx:cc:1:A" }),
          activity({ sourceRow: 1, sourceRecordId: "ofx:cc:1:B" }),
        ],
        diagnostics: [{ kind: "correction", sourceRow: 1, action: "REPLACE", correctedId: "A" }],
      },
      context,
    );
    expect(original.status).toBe("valid");
    expect(correction.status).toBe("error");
    expect(correction.correctionOf).toBe("A");
    expect(correction.localErrorMessages?.general?.[0]?.key).toBe(
      "activity:validation.statement_correction",
    );
    // Review re-validates edited drafts; the correction is still not applied.
    expect(validateDraft({ ...correction, amount: "5" }).status).toBe("error");
  });

  it("names the file's type on a row the importer left without one", async () => {
    const [held] = draftsFromStatement(
      {
        activities: [activity({ sourceRow: 0, activityType: null })],
        diagnostics: [{ kind: "unknownType", sourceRow: 0, raw: "Cancel Buy" }],
      },
      context,
    );
    expect(held.status).toBe("error");
    expect(held.typeInFile).toBe("Cancel Buy");
    const i18n = createInstance();
    await i18n.init({ lng: "en", resources: { en: { activity: en } } });
    expect(
      formatDraftErrors(i18n.t, held.errors.activityType, held.localErrorMessages?.activityType),
    ).toEqual([
      `The file says "Cancel Buy", which isn't imported as it is. Choose a type for this row, or skip it.`,
    ]);
    // Review re-validates edited drafts: the label stays until a type is chosen.
    expect(validateDraft({ ...held, amount: "5" }).errors.activityType?.[0]).toContain(
      "Cancel Buy",
    );
    expect(validateDraft({ ...held, activityType: "BUY" }).errors.activityType).toBeUndefined();
  });
});

describe("buildInterpretStatementRequest", () => {
  const parseConfig = {} as Parameters<typeof buildInterpretStatementRequest>[0];
  const mapping = { fieldMappings: {}, activityMappings: {}, symbolMappings: {} };

  it("names the importer only when one reads the file", () => {
    expect(
      buildInterpretStatementRequest(parseConfig, mapping, undefined, "wealthsimple").importer,
    ).toBe("wealthsimple");
    expect(buildInterpretStatementRequest(parseConfig, mapping)).not.toHaveProperty("importer");
  });

  it("sends the app's timezone beside the device's, and only when one is set", () => {
    const timezone = Intl.DateTimeFormat().resolvedOptions().timeZone;
    expect(buildInterpretStatementRequest(parseConfig, mapping, "Asia/Tokyo")).toMatchObject({
      timezone,
      appTimezone: "Asia/Tokyo",
    });
    for (const unset of [undefined, ""]) {
      const request = buildInterpretStatementRequest(parseConfig, mapping, unset);
      expect(request.timezone).toBe(timezone);
      expect(request).not.toHaveProperty("appTimezone");
    }
  });
});
