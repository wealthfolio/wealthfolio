import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { describe, expect, it } from "vitest";
import { ImportFormat } from "@/lib/constants";
import { ActivityType, ImportType } from "@/lib/types";
import { collectCsvAccountValues } from "../utils/account-matching";
import { importerFieldMappings } from "../utils/statement-importers";
import {
  CASH_TRANSACTION_IMPORT_PROFILE,
  CREDIT_CARD_TRANSACTION_IMPORT_PROFILE,
  DEFAULT_ACTIVITY_IMPORT_PROFILE,
} from "../utils/activity-import-profile";
import {
  computeFieldMappings,
  initializeColumnMapping,
  useImportMapping,
} from "./use-import-mapping";

function createWrapper() {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });

  return function Wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
  };
}

describe("CSV column auto-mapping", () => {
  it("assigns a Wealthsimple chequing export's accounts by number, as its importer does", () => {
    const headers = [
      "transaction_date",
      "transaction_time",
      "account_number",
      "account_name",
      "account_type",
      "transaction_type",
      "amount",
    ];
    const rows = [
      [
        "2026-02-02",
        "09:15:30",
        "10000001",
        "Chequing",
        "Chequing",
        "Internal Transfer",
        "-100.00",
      ],
      ["2026-02-02", "09:15:30", "10000002", "Savings", "Chequing", "Internal Transfer", "100.00"],
    ];

    const mapping = computeFieldMappings(headers, importerFieldMappings("wealthsimple"));

    expect(collectCsvAccountValues(rows, headers, mapping[ImportFormat.ACCOUNT])).toEqual([
      "10000001",
      "10000002",
    ]);
  });

  const bankHeaders = [
    "Transaction Date",
    "Transaction Type",
    "Sort Code",
    "Account Number",
    "Transaction Description",
    "Debit Amount",
    "Credit Amount",
    "Balance",
  ];
  const canonicalHeaders = ["date", "account", "amount", "activityType", "subtype", "notes"];

  const profiles = [
    { name: "investment", profile: DEFAULT_ACTIVITY_IMPORT_PROFILE },
    { name: "cash", profile: CASH_TRANSACTION_IMPORT_PROFILE },
    { name: "credit card", profile: CREDIT_CARD_TRANSACTION_IMPORT_PROFILE },
  ];

  describe.each(profiles)("$name imports", ({ profile }) => {
    it.each(["appended", "prepended"])(
      "prefers canonical columns when they are %s to bank columns",
      (position) => {
        const headers =
          position === "appended"
            ? [...bankHeaders, ...canonicalHeaders]
            : [...canonicalHeaders, ...bankHeaders];

        expect(computeFieldMappings(headers, undefined, profile)).toEqual({
          date: "date",
          account: "account",
          amount: "amount",
          activityType: "activityType",
          subtype: "subtype",
          notes: "notes",
          description: "Transaction Description",
        });
      },
    );

    it("matches canonical names ignoring case and surrounding whitespace", () => {
      expect(
        computeFieldMappings(
          [...bankHeaders, " DATE ", " ACTIVITYTYPE ", " Amount ", " NOTES "],
          undefined,
          profile,
        ),
      ).toMatchObject({
        date: " DATE ",
        activityType: " ACTIVITYTYPE ",
        amount: " Amount ",
        notes: " NOTES ",
      });
    });

    it("preserves explicit saved mappings over canonical columns", () => {
      const saved = {
        date: "Transaction Date",
        account: "Account Number",
        activityType: "Transaction Type",
        description: "Transaction Description",
        amount: ["Debit Amount", "Credit Amount"],
      };

      expect(
        computeFieldMappings([...bankHeaders, ...canonicalHeaders], saved, profile),
      ).toMatchObject(saved);
    });

    it("keeps fields a saved template set to Ignore", () => {
      const saved = { date: "Transaction Date", amount: "", description: "" };
      const once = computeFieldMappings([...bankHeaders, ...canonicalHeaders], saved, profile);

      expect(once).toMatchObject(saved);
      // A template saved before the description had its own field.
      const legacy = { date: "Transaction Date", amount: "", comment: "" };
      expect(
        computeFieldMappings([...bankHeaders, ...canonicalHeaders], legacy, profile),
      ).toMatchObject(saved);
      expect(
        computeFieldMappings([...bankHeaders, ...canonicalHeaders], once, profile),
      ).toMatchObject(saved);
    });

    it("falls back to auto-detection when a saved column is missing", () => {
      expect(
        computeFieldMappings(
          [...bankHeaders, ...canonicalHeaders],
          { date: "Missing Date", amount: ["Missing Debit", "Missing Credit"] },
          profile,
        ),
      ).toMatchObject({ date: "date", amount: "amount" });
    });
  });

  it("prefers canonical investment fields over earlier aliases", () => {
    expect(
      initializeColumnMapping(["Ticker", "Price", "Total", "symbol", "unitPrice", "amount"]),
    ).toEqual({ symbol: "symbol", unitPrice: "unitPrice", amount: "amount" });
  });

  it("continues matching exact, word-boundary, and substring aliases without canonical columns", () => {
    expect(
      initializeColumnMapping([
        "TransactionDateUTC",
        "Transaction Type",
        "Trade Currency (ISO)",
        "Net Amount",
        "Memo",
      ]),
    ).toEqual({
      date: "TransactionDateUTC",
      activityType: "Transaction Type",
      currency: "Trade Currency (ISO)",
      amount: "Net Amount",
      description: "Memo",
    });
  });

  it.each([CASH_TRANSACTION_IMPORT_PROFILE, CREDIT_CARD_TRANSACTION_IMPORT_PROFILE])(
    "treats a bank's Amount column as canonical alongside Debit and Credit ($label)",
    (profile) => {
      expect(
        computeFieldMappings(["Date", "Amount", "Debit", "Credit"], undefined, profile),
      ).toEqual({ date: "Date", amount: "Amount" });
    },
  );

  it.each([CASH_TRANSACTION_IMPORT_PROFILE, CREDIT_CARD_TRANSACTION_IMPORT_PROFILE])(
    "preserves debit/credit fallbacks when there is no canonical amount ($label)",
    (profile) => {
      expect(
        computeFieldMappings(
          ["Date", "Debit Amount", "Credit Amount", "Market Value"],
          undefined,
          profile,
        ),
      ).toEqual({ date: "Date", amount: ["Debit Amount", "Credit Amount"] });
    },
  );
});

describe("useImportMapping activity type mappings", () => {
  it("keeps the quantity column when a base amount has no quote amount beside it", () => {
    expect(
      initializeColumnMapping(["Quantity (shares)", "Base amount", "Net Amount"]),
    ).toMatchObject({ quantity: "Quantity (shares)", amount: "Net Amount" });
  });

  it("maps the base and quote columns of a crypto trade export", () => {
    // Delta by eToro (#562).
    expect(
      initializeColumnMapping([
        "Date",
        "Way",
        "Base amount",
        "Base currency (name)",
        "Base type",
        "Quote amount",
        "Quote currency",
        "Exchange",
        "Sent/Received from",
        "Sent to",
        "Fee amount",
        "Fee currency (name)",
        "Broker",
        "Notes",
        "Sync Base Holding",
        "Leverage Metadata",
      ]),
    ).toMatchObject({
      quantity: "Base amount",
      amount: "Quote amount",
      currency: "Quote currency",
    });
  });

  it("does not auto-map market value into generic amount", () => {
    const mapping = initializeColumnMapping(["Date", "Market Value", "Amount"]);

    expect(mapping[ImportFormat.AMOUNT]).toBe("Amount");
  });

  it("leaves standalone market value unmapped without explicit field semantics", () => {
    const mapping = initializeColumnMapping(["Date", "Market Value"]);

    expect(mapping[ImportFormat.AMOUNT]).toBeUndefined();
  });

  it("auto-maps tax and withholding aliases", () => {
    const tradeMapping = initializeColumnMapping(["Date", "Stamp Duty", "Amount"]);
    const incomeMapping = initializeColumnMapping(["Date", "Withholding Tax", "Amount"]);

    expect(tradeMapping[ImportFormat.TAX]).toBe("Stamp Duty");
    expect(incomeMapping[ImportFormat.TAX]).toBe("Withholding Tax");
  });

  it("starts with exact identity mappings for canonical activity types", () => {
    const { result } = renderHook(() => useImportMapping(), {
      wrapper: createWrapper(),
    });

    expect(result.current.mapping.activityMappings[ActivityType.BUY]).toEqual(["BUY"]);
    expect(result.current.mapping.activityMappings[ActivityType.WITHDRAWAL]).toEqual([
      "WITHDRAWAL",
    ]);
  });

  it("stores full normalized labels and clears mappings without leaving empty keys", () => {
    const { result } = renderHook(
      () =>
        useImportMapping({
          defaultMapping: {
            accountId: "acc-1",
            importType: ImportType.ACTIVITY,
            name: "",
            fieldMappings: {},
            activityMappings: {},
            symbolMappings: {},
            accountMappings: {},
            symbolMappingMeta: {},
          },
        }),
      { wrapper: createWrapper() },
    );

    act(() => {
      result.current.handleActivityTypeMapping("Dividend Qualified", ActivityType.DIVIDEND);
    });

    expect(result.current.mapping.activityMappings[ActivityType.DIVIDEND]).toEqual([
      "DIVIDEND_QUALIFIED",
    ]);

    act(() => {
      result.current.handleActivityTypeMapping("Dividend Qualified", "");
    });

    expect(result.current.mapping.activityMappings[ActivityType.DIVIDEND]).toBeUndefined();
    expect(result.current.mapping.activityMappings[""]).toBeUndefined();
  });

  it("remaps one csv label without colliding with a different longer label", () => {
    const { result } = renderHook(
      () =>
        useImportMapping({
          defaultMapping: {
            accountId: "acc-1",
            importType: ImportType.ACTIVITY,
            name: "",
            fieldMappings: {},
            activityMappings: {},
            symbolMappings: {},
            accountMappings: {},
            symbolMappingMeta: {},
          },
        }),
      { wrapper: createWrapper() },
    );

    act(() => {
      result.current.handleActivityTypeMapping("Transfer Out Fee", ActivityType.FEE);
    });

    act(() => {
      result.current.handleActivityTypeMapping("Transfer Out", ActivityType.TRANSFER_OUT);
    });

    expect(result.current.mapping.activityMappings[ActivityType.FEE]).toEqual(["TRANSFER_OUT_FEE"]);
    expect(result.current.mapping.activityMappings[ActivityType.TRANSFER_OUT]).toEqual([
      "TRANSFER_OUT",
    ]);
  });

  it("preserves provider metadata when mapping a CSV symbol from search", () => {
    const { result } = renderHook(() => useImportMapping(), {
      wrapper: createWrapper(),
    });

    act(() => {
      result.current.handleSymbolMapping("SHOP.TO", "SHOP", {
        symbol: "SHOP.TO",
        canonicalSymbol: "SHOP",
        canonicalExchangeMic: "XTSE",
        exchange: "TOR",
        exchangeMic: "XTSE",
        currency: "CAD",
        shortName: "Shopify",
        longName: "Shopify Inc.",
        quoteType: "EQUITY",
        index: "quotes",
        score: 100,
        typeDisplay: "Equity",
        providerId: "YAHOO",
        providerSymbol: "SHOP.TO",
      });
    });

    expect(result.current.mapping.symbolMappings["SHOP.TO"]).toBe("SHOP");
    expect(result.current.mapping.symbolMappingMeta?.["SHOP.TO"]).toMatchObject({
      exchangeMic: "XTSE",
      quoteCcy: "CAD",
      instrumentType: "EQUITY",
      providerId: "YAHOO",
      providerSymbol: "SHOP.TO",
    });
  });
});

describe("CSV statement text and notes mapping", () => {
  // An import before descriptions hashed the text its comment field picked:
  // "Comment" wherever it was, else the first text column. Its notes lookup
  // finds that text again only if the same column fills the notes.
  it.each([
    [["Date", "Comments", "Notes", "Description", "Amount"], "Comments"],
    [["Date", "Notes", "Comments", "Description", "Amount"], "Notes"],
    [["Date", "Notes", "Comment", "Description", "Amount"], "Comment"],
  ])("fills the notes from the column the comment field took in %j", (headers, notes) => {
    const mappings = computeFieldMappings(headers);
    expect(mappings[ImportFormat.NOTES]).toBe(notes);
    expect(mappings[ImportFormat.DESCRIPTION]).toBe("Description");
  });

  it("maps description headers and note headers to separate fields", () => {
    expect(
      initializeColumnMapping(
        ["Date", "Notes", "Description", "Amount"],
        DEFAULT_ACTIVITY_IMPORT_PROFILE,
      ),
    ).toMatchObject({
      [ImportFormat.DESCRIPTION]: "Description",
      [ImportFormat.NOTES]: "Notes",
    });
    expect(
      initializeColumnMapping(
        ["Date", "Memo", "Comment", "Amount"],
        CASH_TRANSACTION_IMPORT_PROFILE,
      ),
    ).toMatchObject({
      [ImportFormat.DESCRIPTION]: "Memo",
      [ImportFormat.NOTES]: "Comment",
    });
  });

  it("maps payee and description headers apart, in either order", () => {
    // A Monzo-style export.
    expect(
      initializeColumnMapping(
        ["Date", "Type", "Name", "Category", "Amount", "Notes and #tags", "Description"],
        CASH_TRANSACTION_IMPORT_PROFILE,
      ),
    ).toMatchObject({
      [ImportFormat.PAYEE]: "Name",
      [ImportFormat.DESCRIPTION]: "Description",
      [ImportFormat.NOTES]: "Notes and #tags",
    });
    for (const headers of [
      ["Date", "Merchant", "Narrative", "Amount"],
      ["Date", "Narrative", "Merchant", "Amount"],
    ]) {
      expect(
        initializeColumnMapping(headers, CREDIT_CARD_TRANSACTION_IMPORT_PROFILE),
      ).toMatchObject({
        [ImportFormat.PAYEE]: "Merchant",
        [ImportFormat.DESCRIPTION]: "Narrative",
      });
    }
  });

  it("has no payee in investment imports", () => {
    expect(
      computeFieldMappings(
        ["Date", "Payee", "Description", "Amount"],
        { payee: "Payee" },
        DEFAULT_ACTIVITY_IMPORT_PROFILE,
      ),
    ).not.toHaveProperty(ImportFormat.PAYEE);
  });

  it("takes the first of several payee or description headers, as the comment field did", () => {
    expect(
      initializeColumnMapping(
        ["Date", "Name", "Payee", "Memo", "Description", "Amount"],
        CASH_TRANSACTION_IMPORT_PROFILE,
      ),
    ).toMatchObject({ [ImportFormat.PAYEE]: "Name", [ImportFormat.DESCRIPTION]: "Memo" });
    expect(
      initializeColumnMapping(
        ["Date", "Details", "Description", "Amount"],
        CASH_TRANSACTION_IMPORT_PROFILE,
      ),
    ).toMatchObject({ [ImportFormat.DESCRIPTION]: "Details" });
  });

  it("maps Wealthfolio's own export: description and its comment column", () => {
    const exported = [
      "id",
      "accountId",
      "symbol",
      "activityType",
      "date",
      "quantity",
      "unitPrice",
      "currency",
      "fee",
      "amount",
      "comment",
      "fxRate",
      "subtype",
      "description",
    ];
    expect(
      computeFieldMappings(exported, undefined, DEFAULT_ACTIVITY_IMPORT_PROFILE),
    ).toMatchObject({
      [ImportFormat.DESCRIPTION]: "description",
      [ImportFormat.NOTES]: "comment",
    });
  });

  describe("with a saved mapping of the old comment field to comment", () => {
    const exported = ["accountId", "activityType", "date", "amount", "comment", "description"];
    const profiles = [
      DEFAULT_ACTIVITY_IMPORT_PROFILE,
      CASH_TRANSACTION_IMPORT_PROFILE,
      CREDIT_CARD_TRANSACTION_IMPORT_PROFILE,
    ];

    it.each(["comment", ["comment"], ["memo", "comment"]])(
      "keeps both texts of Wealthfolio's own export (saved as %j)",
      (comment) => {
        for (const profile of profiles) {
          const mappings = computeFieldMappings(exported, { comment }, profile);
          expect(mappings[ImportFormat.DESCRIPTION]).toBe("description");
          expect(mappings[ImportFormat.NOTES]).toBe("comment");
        }
      },
    );

    it.each([
      ["an export from before descriptions", exported.slice(0, -1)],
      ["another file with both columns", ["date", "amount", "comment", "description"]],
    ])("still reads comment as the description in %s", (_, headers) => {
      for (const profile of profiles) {
        const mappings = computeFieldMappings(headers, { comment: "comment" }, profile);
        expect(mappings[ImportFormat.DESCRIPTION]).toBe("comment");
        expect(mappings).not.toHaveProperty(ImportFormat.NOTES);
      }
    });

    it("also maps the payee name a source gave", () => {
      const mappings = computeFieldMappings(
        [...exported, "payee", "importedPayee"],
        { comment: "comment" },
        CASH_TRANSACTION_IMPORT_PROFILE,
      );
      expect(mappings).toMatchObject({
        [ImportFormat.PAYEE]: "importedPayee",
        [ImportFormat.DESCRIPTION]: "description",
        [ImportFormat.NOTES]: "comment",
      });
    });

    it("keeps a description the user mapped to comment", () => {
      const mappings = computeFieldMappings(exported, { description: "comment" });
      expect(mappings[ImportFormat.DESCRIPTION]).toBe("comment");
    });
  });

  it("maps the name a source gave, not the payee shown, from Wealthfolio's own export", () => {
    for (const headers of [
      ["date", "amount", "comment", "description", "payee", "importedPayee"],
      ["date", "amount", "importedPayee", "payee", "description", "comment"],
    ]) {
      const mappings = computeFieldMappings(headers, undefined, CASH_TRANSACTION_IMPORT_PROFILE);
      expect(mappings).toMatchObject({
        [ImportFormat.PAYEE]: "importedPayee",
        [ImportFormat.DESCRIPTION]: "description",
        [ImportFormat.NOTES]: "comment",
      });
      expect(Object.values(mappings)).not.toContain("payee");
    }
  });

  // An export of cash and investment accounts is read with the investment
  // profile, and the key of each cash row hashes its imported name.
  it("keeps the imported name of Wealthfolio's own export in every profile", () => {
    const headers = ["date", "amount", "comment", "description", "payee", "importedPayee"];
    for (const profile of [
      DEFAULT_ACTIVITY_IMPORT_PROFILE,
      CASH_TRANSACTION_IMPORT_PROFILE,
      CREDIT_CARD_TRANSACTION_IMPORT_PROFILE,
    ]) {
      const detected = computeFieldMappings(headers, undefined, profile);
      expect(detected[ImportFormat.PAYEE]).toBe("importedPayee");
      // Each later step computes the mappings again from the last ones.
      const saved = computeFieldMappings(headers, detected, profile);
      expect(saved[ImportFormat.PAYEE]).toBe("importedPayee");
    }
  });

  it("maps no other payee column in an investment file", () => {
    const headers = ["date", "amount", "Merchant", "payee"];
    for (const saved of [undefined, { payee: "payee" }]) {
      expect(computeFieldMappings(headers, saved)).not.toHaveProperty(ImportFormat.PAYEE);
    }
  });

  it("maps a lone merchant column to the payee", () => {
    const mappings = initializeColumnMapping(
      ["Transaction Date", "Merchant", "Amount"],
      CREDIT_CARD_TRANSACTION_IMPORT_PROFILE,
    );
    expect(mappings).toMatchObject({ [ImportFormat.PAYEE]: "Merchant" });
    expect(mappings).not.toHaveProperty(ImportFormat.DESCRIPTION);
  });

  it("takes a header that only contains a payee word in a file without a description", () => {
    const loose = ["Date", "Beneficiary Name", "Amount"];
    expect(computeFieldMappings(loose, undefined, CASH_TRANSACTION_IMPORT_PROFILE)).toMatchObject({
      [ImportFormat.PAYEE]: "Beneficiary Name",
    });

    for (const [headers, saved] of [
      [["Date", "Description", "Merchant Category", "Amount"], undefined],
      [["Date", "Text", "Merchant Category", "Amount"], { description: "Text" }],
    ] as const) {
      expect(
        computeFieldMappings([...headers], saved, CASH_TRANSACTION_IMPORT_PROFILE),
      ).not.toHaveProperty(ImportFormat.PAYEE);
    }
  });

  it("does not take the other party's account for the user's own", () => {
    const wise = [
      "Date",
      "Amount",
      "Currency",
      "Description",
      "Payee Name",
      "Payee Account Number",
    ];
    for (const profile of [DEFAULT_ACTIVITY_IMPORT_PROFILE, CASH_TRANSACTION_IMPORT_PROFILE]) {
      for (const headers of [
        wise,
        ["Date", "Amount", "Counterparty Account", "Counterparty Name"],
        ["Date", "Amount", "Beneficiary Account Number", "Beneficiary Name"],
      ]) {
        const mappings = computeFieldMappings(headers, undefined, profile);
        expect(mappings).not.toHaveProperty(ImportFormat.ACCOUNT);
        expect(mappings[ImportFormat.PAYEE] ?? "").not.toContain("Account");
      }
      expect(computeFieldMappings([...wise, "Account"], undefined, profile)).toMatchObject({
        [ImportFormat.ACCOUNT]: "Account",
      });
    }
  });

  it("keeps a saved mapping of a payee header to the old comment field", () => {
    const mappings = computeFieldMappings(
      ["Date", "Payee", "Amount"],
      { comment: "Payee" },
      CASH_TRANSACTION_IMPORT_PROFILE,
    );
    expect(mappings[ImportFormat.DESCRIPTION]).toBe("Payee");
    expect(mappings).not.toHaveProperty(ImportFormat.PAYEE);
  });

  it("keeps unclaimed amount columns when a saved mapping claims one", () => {
    const mappings = computeFieldMappings(
      ["Date", "Debit Amount", "Credit Amount", "Fee"],
      { fee: "Debit Amount" },
      CASH_TRANSACTION_IMPORT_PROFILE,
    );
    expect(mappings[ImportFormat.FEE]).toBe("Debit Amount");
    expect(mappings[ImportFormat.AMOUNT]).toBe("Credit Amount");
  });

  it("maps another notes header when a saved mapping claims Comment", () => {
    const mappings = computeFieldMappings(
      ["Date", "Amount", "Comment", "Notes"],
      { comment: "Comment" },
      DEFAULT_ACTIVITY_IMPORT_PROFILE,
    );
    expect(mappings[ImportFormat.DESCRIPTION]).toBe("Comment");
    expect(mappings[ImportFormat.NOTES]).toBe("Notes");
  });

  it("does not also map a header a saved mapping claims", () => {
    const headers = ["Date", "Amount", "Comment"];
    for (const profile of [DEFAULT_ACTIVITY_IMPORT_PROFILE, CASH_TRANSACTION_IMPORT_PROFILE]) {
      const mappings = computeFieldMappings(headers, { comment: "Comment" }, profile);
      expect(mappings[ImportFormat.DESCRIPTION]).toBe("Comment");
      expect(mappings).not.toHaveProperty(ImportFormat.NOTES);
    }
  });

  it("reads a saved mapping for the old comment field as the description", () => {
    const headers = ["Date", "Amount", "Narrative", "Notes"];
    const saved = { comment: "Narrative" };

    for (const profile of [DEFAULT_ACTIVITY_IMPORT_PROFILE, CASH_TRANSACTION_IMPORT_PROFILE]) {
      const mappings = computeFieldMappings(headers, saved, profile);
      expect(mappings[ImportFormat.DESCRIPTION]).toBe("Narrative");
      expect(mappings[ImportFormat.NOTES]).toBe("Notes");
      expect(mappings).not.toHaveProperty("comment");
    }
  });
});
