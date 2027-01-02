import i18n from "i18next";
import enAi from "@/i18n/locales/en/ai.json";
import zhAi from "@/i18n/locales/zh/ai.json";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { AccountType, ActivityType } from "@/lib/constants";
import type { InterpretStatementRequest } from "@/lib/types";
import type { ImportCsvMappingOutput } from "../types";
import { DONT_IMPORT } from "../lib/file-accounts";
import { useChatImportSession } from "./use-chat-import-session";

const adapterMocks = vi.hoisted(() => ({
  checkActivitiesImport: vi.fn(),
  createAsset: vi.fn(),
  getAccounts: vi.fn(),
  importActivities: vi.fn(),
  interpretStatement: vi.fn(),
  linkAccountTemplate: vi.fn(),
  parseStatement: vi.fn(),
  previewImportAssets: vi.fn(),
  saveAccountImportMapping: vi.fn(),
  updateToolResult: vi.fn(),
  logger: {
    error: vi.fn(),
    warn: vi.fn(),
  },
}));

const spendingInvalidationMocks = vi.hoisted(() => ({
  invalidateSpendingCaches: vi.fn(),
}));

/**
 * Stands in for the backend interpreter on the plain tables these tests use:
 * it reads the table the parseStatement mock last returned, takes each mapped
 * column as written and matches type labels exactly.
 */
async function fakeInterpretStatement(
  _file: File,
  { mapping: statementMapping }: InterpretStatementRequest,
) {
  const parsed = (await adapterMocks.parseStatement.mock.results.at(-1)?.value) as
    | { headers: string[]; rows: string[][] }
    | undefined;
  const headers = parsed?.headers ?? [];
  const cell = (row: string[], field: string): string | null => {
    const mapped = statementMapping.fieldMappings[field];
    const names = mapped === undefined ? [] : Array.isArray(mapped) ? mapped : [mapped];
    for (const name of names) {
      const value = row[headers.lastIndexOf(name)]?.trim();
      if (value) return value;
    }
    return null;
  };
  const activityType = (label: string | null) =>
    Object.entries(statementMapping.activityMappings).find(([, labels]) =>
      labels?.some((value) => value.toUpperCase() === label?.toUpperCase()),
    )?.[0] ?? null;
  return {
    activities: (parsed?.rows ?? []).map((row, sourceRow) => {
      const date = cell(row, "date");
      return {
        sourceRow,
        lineNumber: sourceRow + 1,
        date: date && /^\d{4}-\d{2}-\d{2}$/.test(date) ? `${date}T00:00:00.000Z` : (date ?? ""),
        activityType: activityType(cell(row, "activityType")),
        subtype: null,
        symbol: statementMapping.ignoreAssetFields ? null : cell(row, "symbol"),
        symbolName: null,
        isin: null,
        instrumentType: null,
        exchangeMic: null,
        quoteCcy: null,
        quoteMode: null,
        providerId: null,
        providerSymbol: null,
        quantity: statementMapping.ignoreAssetFields ? null : cell(row, "quantity"),
        unitPrice: statementMapping.ignoreAssetFields ? null : cell(row, "unitPrice"),
        amount: cell(row, "amount")?.replace(/^-/, "") ?? null,
        fee: cell(row, "fee"),
        tax: null,
        fxRate: null,
        currency: cell(row, "currency"),
        accountId: cell(row, "account"),
        description: cell(row, "description"),
        payee: cell(row, "payee"),
        comment: cell(row, "notes"),
        isExternal: null,
      };
    }),
    diagnostics: [],
  };
}

vi.mock("@/adapters", () => adapterMocks);
vi.mock("@/features/spending/lib/invalidation", () => spendingInvalidationMocks);

function createWrapper() {
  const queryClient = new QueryClient({
    defaultOptions: {
      queries: { retry: false },
      mutations: { retry: false },
    },
  });

  return function Wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
  };
}

/** The app's accounts are the ones the tool result lists. */
function listAccountsOf(source: ImportCsvMappingOutput, details: Record<string, object> = {}) {
  adapterMocks.getAccounts.mockResolvedValue(
    source.availableAccounts.map((account) => ({
      isActive: true,
      ...account,
      ...details[account.id],
    })),
  );
}

const mapping = {
  csvContent: "Date,Symbol,Quantity,Price,Type\n2024-01-15,NEWCO,2,10,Buy",
  appliedMapping: {
    name: "AI Import",
    accountId: "acct-1",
    importType: "CSV_ACTIVITY",
    fieldMappings: {
      date: "Date",
      symbol: "Symbol",
      quantity: "Quantity",
      unitPrice: "Price",
      activityType: "Type",
    },
    activityMappings: {
      BUY: ["Buy"],
    },
    symbolMappings: {},
    accountMappings: {},
    symbolMappingMeta: {},
  },
  parseConfig: {
    defaultCurrency: "USD",
    dateFormat: "auto",
    decimalSeparator: ".",
    thousandsSeparator: ",",
  },
  accountId: "acct-1",
  detectedHeaders: ["Date", "Symbol", "Quantity", "Price", "Type"],
  sampleRows: [["2024-01-15", "NEWCO", "2", "10", "Buy"]],
  totalRows: 1,
  mappingConfidence: "HIGH",
  availableAccounts: [{ id: "acct-1", name: "Brokerage", currency: "USD" }],
} as ImportCsvMappingOutput;

describe("useChatImportSession", () => {
  it("localizes missing CSV without starting provider or import work", async () => {
    i18n.addResourceBundle("zh", "ai", zhAi, true, true);
    await i18n.changeLanguage("zh");
    try {
      const { result, unmount } = renderHook(
        () => useChatImportSession({ mapping: { ...mapping, csvContent: "" } }),
        { wrapper: createWrapper() },
      );
      await waitFor(() => expect(result.current.error).toBe(zhAi.importSessionErrors.missingCsv));
      expect(adapterMocks.parseStatement).not.toHaveBeenCalled();
      expect(adapterMocks.importActivities).not.toHaveBeenCalled();
      unmount();
    } finally {
      await i18n.changeLanguage("en");
    }
  });

  beforeEach(() => {
    vi.clearAllMocks();
    adapterMocks.interpretStatement.mockImplementation(fakeInterpretStatement);
    listAccountsOf(mapping);
    adapterMocks.parseStatement.mockResolvedValue({
      headers: ["Date", "Symbol", "Quantity", "Price", "Type"],
      rows: [["2024-01-15", "NEWCO", "2", "10", "Buy"]],
      detectedConfig: {
        defaultCurrency: "USD",
        dateFormat: "auto",
        decimalSeparator: ".",
        thousandsSeparator: ",",
      },
      errors: [],
      rowCount: 1,
    });
    adapterMocks.checkActivitiesImport.mockResolvedValue([]);
    adapterMocks.previewImportAssets.mockImplementation(
      ({ candidates }: { candidates: { key: string }[] }) => [
        {
          key: candidates[0].key,
          status: "AUTO_RESOLVED_NEW_ASSET",
          resolutionSource: "AUTO",
          draft: {
            kind: "INVESTMENT",
            name: "NewCo",
            displayCode: "NEWCO",
            isActive: true,
            quoteMode: "MARKET",
            quoteCcy: "USD",
            instrumentType: "EQUITY",
            instrumentSymbol: "NEWCO",
          },
        },
      ],
    );
    adapterMocks.createAsset.mockResolvedValue({ id: "asset-newco" });
    adapterMocks.importActivities.mockResolvedValue({
      importRunId: "run-1",
      summary: { success: true, imported: 1 },
      activities: [],
    });
    adapterMocks.saveAccountImportMapping.mockResolvedValue(undefined);
    adapterMocks.updateToolResult.mockResolvedValue(undefined);
  });

  it("creates auto-resolved pending assets before importing chat CSV drafts", async () => {
    const { result } = renderHook(() => useChatImportSession({ mapping }), {
      wrapper: createWrapper(),
    });

    await waitFor(() => expect(result.current.status).toBe("ready"));

    await act(async () => {
      await result.current.confirm();
    });

    expect(adapterMocks.createAsset).toHaveBeenCalledWith(
      expect.objectContaining({
        instrumentSymbol: "NEWCO",
        quoteCcy: "USD",
        instrumentType: "EQUITY",
      }),
    );
    expect(adapterMocks.importActivities).toHaveBeenCalledWith({
      activities: [
        expect.objectContaining({
          assetId: "asset-newco",
          symbol: "NEWCO",
        }),
      ],
    });
    expect(spendingInvalidationMocks.invalidateSpendingCaches).toHaveBeenCalledTimes(1);
  });

  it("marks the chat once, through the card, after the import lands", async () => {
    const markToolResult = vi.fn().mockResolvedValue(false);
    const { result } = renderHook(() => useChatImportSession({ mapping, markToolResult }), {
      wrapper: createWrapper(),
    });
    await waitFor(() => expect(result.current.status).toBe("ready"));

    await act(async () => {
      await result.current.confirm();
    });

    expect(markToolResult).toHaveBeenCalledTimes(1);
    expect(markToolResult).toHaveBeenCalledWith(
      expect.objectContaining({ submitted: true, importedCount: 1, importRunId: "run-1" }),
    );
    // A failed mark is the card's to show and retry; the import stays done.
    expect(result.current.submitted).toBe(true);
    expect(adapterMocks.importActivities).toHaveBeenCalledTimes(1);
    expect(adapterMocks.updateToolResult).not.toHaveBeenCalled();
  });

  it("reads the file with the importer the tool names and links its template", async () => {
    adapterMocks.linkAccountTemplate.mockResolvedValue(undefined);
    adapterMocks.parseStatement.mockResolvedValue({
      headers: ["effective_date", "account_id", "activity_type", "net_cash_amount"],
      rows: [["2026-01-02", "WK1", "MoneyMovement", "10"]],
      detectedConfig: { defaultCurrency: "CAD" },
      errors: [],
      rowCount: 1,
      detectedImporters: ["wealthsimple"],
    });
    adapterMocks.interpretStatement.mockResolvedValue({
      activities: [
        {
          ...(
            await fakeInterpretStatement(new File([], "x"), {
              parseConfig: {},
              mapping: { fieldMappings: {}, activityMappings: {}, symbolMappings: {} },
            } as unknown as InterpretStatementRequest)
          ).activities[0],
          date: "2026-01-02T05:00:00.000Z",
          activityType: "DEPOSIT",
          amount: "10",
          currency: "CAD",
          accountId: "WK1",
        },
      ],
      diagnostics: [],
    });
    const importerMapping: ImportCsvMappingOutput = {
      ...mapping,
      csvContent:
        "effective_date,account_id,activity_type,net_cash_amount\n2026-01-02,WK1,MoneyMovement,10",
      appliedMapping: {
        ...mapping.appliedMapping,
        fieldMappings: {},
        activityMappings: {},
      },
      importer: "wealthsimple",
    };

    const { result } = renderHook(() => useChatImportSession({ mapping: importerMapping }), {
      wrapper: createWrapper(),
    });
    await waitFor(() => expect(result.current.status).toBe("ready"));

    const request = adapterMocks.interpretStatement.mock.calls[0]?.[1] as InterpretStatementRequest;
    expect(request.importer).toBe("wealthsimple");
    expect(request.mapping.fieldMappings).toMatchObject({
      account: ["account_id", "account_number"],
      activityType: "activity_type",
    });

    await act(async () => {
      await result.current.confirm();
    });

    // As picking the importer in the wizard does; no mapping of its own is saved.
    expect(adapterMocks.linkAccountTemplate).toHaveBeenCalledWith(
      "acct-1",
      "system_wealthsimple",
      "CSV_ACTIVITY",
    );
    expect(adapterMocks.saveAccountImportMapping).not.toHaveBeenCalled();
  });

  it("keeps a row matched to a stored activity in the check and the import", async () => {
    adapterMocks.parseStatement.mockResolvedValue({
      headers: ["Date", "Symbol", "Quantity", "Price", "Type"],
      rows: [
        ["2024-01-15", "NEWCO", "2", "10", "Buy"],
        ["2024-01-15", "NEWCO", "2", "10", "Buy"],
      ],
      detectedConfig: {
        defaultCurrency: "USD",
        dateFormat: "auto",
        decimalSeparator: ".",
        thousandsSeparator: ",",
      },
      errors: [],
      rowCount: 2,
    });
    // The backend matches the first row to a stored activity; the second
    // stays importable only while the first is in the batch.
    adapterMocks.checkActivitiesImport.mockImplementation(
      ({ activities }: { activities: { lineNumber?: number }[] }) =>
        activities.map((activity) =>
          activity.lineNumber === 1
            ? {
                ...activity,
                isValid: true,
                duplicateOfId: "stored-1",
                warnings: { _duplicate: ["Duplicate activity already exists"] },
              }
            : { ...activity, isValid: true },
        ),
    );

    const { result } = renderHook(() => useChatImportSession({ mapping }), {
      wrapper: createWrapper(),
    });
    await waitFor(() => expect(result.current.status).toBe("ready"));
    await waitFor(() => expect(result.current.drafts[0]?.status).toBe("duplicate"));

    await act(async () => {
      await result.current.confirm();
    });

    const checked = adapterMocks.checkActivitiesImport.mock.calls.at(-1)?.[0].activities;
    expect(checked.map((row: { lineNumber?: number }) => row.lineNumber)).toEqual([1, 2]);
    const imported = adapterMocks.importActivities.mock.calls[0][0].activities;
    expect(imported.map((row: { lineNumber?: number }) => row.lineNumber)).toEqual([1, 2]);
    // The matched row is sent as a duplicate, not forced in.
    expect(imported[0]).toMatchObject({ isValid: false, forceImport: false });
  });

  it("saves the repaired mapping used for a successful chat import", async () => {
    adapterMocks.parseStatement.mockResolvedValue({
      headers: ["Date", "Symbol", "Quantity", "Price", "Type"],
      rows: [["2024-01-15", "NEWCO", "2", "10", "Buy"]],
      detectedConfig: {
        defaultCurrency: "USD",
        dateFormat: "auto",
        decimalSeparator: ".",
        thousandsSeparator: ",",
      },
      errors: [],
      rowCount: 1,
    });
    const staleMapping: ImportCsvMappingOutput = {
      ...mapping,
      appliedMapping: {
        ...mapping.appliedMapping,
        fieldMappings: {
          date: "WrongDate",
          symbol: "WrongSymbol",
          quantity: "WrongQuantity",
          unitPrice: "WrongPrice",
          activityType: "WrongType",
        },
        accountMappings: {
          "Manual Brokerage Alias": "acct-1",
        },
      },
      parseConfig: {
        ...mapping.parseConfig,
        skipTopRows: 1,
      },
    };

    const { result } = renderHook(() => useChatImportSession({ mapping: staleMapping }), {
      wrapper: createWrapper(),
    });

    await waitFor(() => expect(result.current.status).toBe("ready"));

    await act(async () => {
      await result.current.confirm();
    });

    expect(adapterMocks.saveAccountImportMapping).toHaveBeenCalledWith(
      expect.objectContaining({
        fieldMappings: expect.objectContaining({
          date: "Date",
          symbol: "Symbol",
          quantity: "Quantity",
          unitPrice: "Price",
          activityType: "Type",
        }),
        parseConfig: expect.objectContaining({ skipTopRows: 1 }),
      }),
    );
    // The tool's skipTopRows is used as given; the file is never reparsed without it.
    expect(adapterMocks.parseStatement).toHaveBeenCalledTimes(1);
    expect(adapterMocks.parseStatement).toHaveBeenCalledWith(
      expect.any(File),
      expect.objectContaining({ skipTopRows: 1 }),
    );
    const savedMapping = adapterMocks.saveAccountImportMapping.mock.calls[0]?.[0];
    expect(savedMapping.accountMappings).toEqual({
      "Manual Brokerage Alias": "acct-1",
    });
  });

  it("replaces stale backend errors after the user changes account", async () => {
    const mappingWithTwoAccounts: ImportCsvMappingOutput = {
      ...mapping,
      availableAccounts: [
        { id: "acct-1", name: "Brokerage", currency: "USD" },
        { id: "acct-2", name: "Test", currency: "USD" },
      ],
    };
    adapterMocks.checkActivitiesImport
      .mockResolvedValueOnce([
        {
          lineNumber: 1,
          isValid: false,
          errors: { general: ["Validation failed: Record not found"] },
        },
      ])
      .mockResolvedValueOnce([
        {
          lineNumber: 1,
          isValid: true,
          warnings: {},
          errors: {},
        },
      ]);

    listAccountsOf(mappingWithTwoAccounts);
    const { result } = renderHook(() => useChatImportSession({ mapping: mappingWithTwoAccounts }), {
      wrapper: createWrapper(),
    });

    await waitFor(() => expect(result.current.stats.errors).toBe(1));

    act(() => result.current.changeAccounts());
    act(() => result.current.chooseAccounts({ "": "acct-2" }));

    await waitFor(() => expect(result.current.stats.valid).toBe(1));
    expect(result.current.stats.errors).toBe(0);
  });

  it("matches check results to drafts by line number around a skipped row", async () => {
    const rows = [
      ["2024-01-15", "NEWCO", "2", "10", "Buy"],
      ["2024-01-16", "NEWCO", "3", "10", "Buy"],
      ["2024-01-15", "NEWCO", "2", "10", "Buy"],
    ];
    adapterMocks.parseStatement.mockResolvedValue({
      headers: ["Date", "Symbol", "Quantity", "Price", "Type"],
      rows,
      detectedConfig: mapping.parseConfig,
      errors: [],
      rowCount: rows.length,
    });
    adapterMocks.checkActivitiesImport.mockResolvedValueOnce(
      [3, 2, 1].map((lineNumber) => ({ lineNumber, isValid: true, warnings: {}, errors: {} })),
    );

    const { result } = renderHook(
      () => useChatImportSession({ mapping: { ...mapping, totalRows: rows.length } }),
      { wrapper: createWrapper() },
    );

    await waitFor(() => expect(result.current.stats.valid).toBe(3));

    act(() => {
      result.current.skipRow(1);
    });
    // Out of line order, and line 2 left out because it is skipped.
    adapterMocks.checkActivitiesImport.mockResolvedValueOnce([
      { lineNumber: 3, isValid: true, warnings: {}, errors: {}, duplicateOfLineNumber: 1 },
      { lineNumber: 1, isValid: true, warnings: {}, errors: {} },
    ]);
    await act(async () => {
      await result.current.revalidate();
    });

    expect(result.current.drafts.map((draft) => draft.status)).toEqual([
      "valid",
      "skipped",
      "duplicate",
    ]);
    expect(result.current.drafts[0]?.duplicateOfLineNumber).toBeUndefined();
    expect(result.current.drafts[2]?.duplicateOfLineNumber).toBe(1);
  });

  it("allows confirm when CSV rows carry valid per-row accounts", async () => {
    adapterMocks.parseStatement.mockResolvedValueOnce({
      headers: ["Date", "Symbol", "Quantity", "Price", "Type", "Account"],
      rows: [["2024-01-15", "NEWCO", "2", "10", "Buy", "Test"]],
      detectedConfig: {
        defaultCurrency: "USD",
        dateFormat: "auto",
        decimalSeparator: ".",
        thousandsSeparator: ",",
      },
      errors: [],
      rowCount: 1,
    });

    const mappingWithRowAccount: ImportCsvMappingOutput = {
      ...mapping,
      accountId: null,
      appliedMapping: {
        ...mapping.appliedMapping,
        accountId: "",
        fieldMappings: {
          ...mapping.appliedMapping.fieldMappings,
          account: "Account",
        },
      },
      availableAccounts: [
        { id: "acct-1", name: "Brokerage", currency: "USD" },
        { id: "acct-2", name: "Test", currency: "USD" },
      ],
    };

    listAccountsOf(mappingWithRowAccount);
    const { result } = renderHook(() => useChatImportSession({ mapping: mappingWithRowAccount }), {
      wrapper: createWrapper(),
    });

    await waitFor(() => expect(result.current.status).toBe("ready"));

    expect(result.current.accountChoices).toEqual({ Test: "acct-2" });
    expect(result.current.drafts[0]?.accountId).toBe("acct-2");
    expect(result.current.canConfirm).toBe(true);
  });

  it("asks for the account first, then reads the file as a card statement", async () => {
    adapterMocks.parseStatement.mockResolvedValue({
      headers: ["Date", "Merchant", "Amount", "Type"],
      rows: [["2024-01-15", "Starbucks", "12.50", "Purchase"]],
      detectedConfig: {
        defaultCurrency: "USD",
        dateFormat: "auto",
        decimalSeparator: ".",
        thousandsSeparator: ",",
      },
      errors: [],
      rowCount: 1,
    });

    const ambiguousCardStatement: ImportCsvMappingOutput = {
      ...mapping,
      csvContent: "Date,Merchant,Amount,Type\n2024-01-15,Starbucks,12.50,Purchase",
      accountId: null,
      appliedMapping: {
        ...mapping.appliedMapping,
        accountId: "",
        fieldMappings: {
          date: "Date",
          symbol: "Merchant",
          amount: "Amount",
          activityType: "Type",
        },
        activityMappings: {
          [ActivityType.WITHDRAWAL]: ["Purchase"],
        },
      },
      availableAccounts: [
        {
          id: "brokerage-1",
          name: "Brokerage",
          currency: "USD",
          accountType: AccountType.SECURITIES,
        },
        {
          id: "card-1",
          name: "Visa",
          currency: "USD",
          accountType: AccountType.CREDIT_CARD,
        },
      ],
    };

    listAccountsOf(ambiguousCardStatement);
    const { result } = renderHook(() => useChatImportSession({ mapping: ambiguousCardStatement }), {
      wrapper: createWrapper(),
    });

    await waitFor(() => expect(result.current.status).toBe("accounts"));
    expect(result.current.fileAccounts).toEqual([{ reference: "", count: 1 }]);
    expect(adapterMocks.interpretStatement).not.toHaveBeenCalled();

    act(() => result.current.chooseAccounts({ "": "card-1" }));

    await waitFor(() => expect(result.current.drafts[0]?.payee).toBe("Starbucks"));

    expect(result.current.importProfile.kind).toBe("transaction");
    expect(result.current.drafts[0]).toMatchObject({
      accountId: "card-1",
      activityType: ActivityType.WITHDRAWAL,
      symbol: undefined,
      payee: "Starbucks",
      description: undefined,
      amount: "12.50",
    });
  });

  it("keeps the tool's parse config once the account is chosen", async () => {
    adapterMocks.parseStatement.mockResolvedValue({
      headers: ["Date", "Merchant", "Amount", "Type"],
      rows: [["2024-01-15", "Starbucks", "12.50", "Purchase"]],
      detectedConfig: {
        defaultCurrency: "USD",
        dateFormat: "auto",
        decimalSeparator: ".",
        thousandsSeparator: ",",
      },
      errors: [],
      rowCount: 1,
    });

    const staleAmbiguousStatement: ImportCsvMappingOutput = {
      ...mapping,
      csvContent: "Date,Merchant,Amount,Type\n2024-01-15,Starbucks,12.50,Purchase",
      accountId: null,
      appliedMapping: {
        ...mapping.appliedMapping,
        accountId: "",
        fieldMappings: {
          date: "Date",
          symbol: "Merchant",
          amount: "Amount",
          activityType: "Type",
        },
        activityMappings: {
          [ActivityType.WITHDRAWAL]: ["Purchase"],
        },
      },
      parseConfig: {
        ...mapping.parseConfig,
        skipTopRows: 1,
      },
      availableAccounts: [
        {
          id: "brokerage-1",
          name: "Brokerage",
          currency: "USD",
          accountType: AccountType.SECURITIES,
        },
        {
          id: "card-1",
          name: "Visa",
          currency: "USD",
          accountType: AccountType.CREDIT_CARD,
        },
      ],
    };

    listAccountsOf(staleAmbiguousStatement);
    const { result } = renderHook(
      () => useChatImportSession({ mapping: staleAmbiguousStatement }),
      { wrapper: createWrapper() },
    );

    await waitFor(() => expect(result.current.status).toBe("accounts"));

    act(() => result.current.chooseAccounts({ "": "card-1" }));

    await waitFor(() => expect(result.current.drafts[0]?.accountId).toBe("card-1"));
    expect(adapterMocks.parseStatement).toHaveBeenLastCalledWith(
      expect.any(File),
      expect.objectContaining({ skipTopRows: 1 }),
    );
    await waitFor(() => expect(result.current.canConfirm).toBe(true));

    await act(async () => {
      await result.current.confirm();
    });

    expect(adapterMocks.saveAccountImportMapping).toHaveBeenCalledWith(
      expect.objectContaining({
        parseConfig: expect.objectContaining({ skipTopRows: 1 }),
      }),
    );
  });

  describe("a file naming several accounts", () => {
    const twoAccounts: ImportCsvMappingOutput = {
      ...mapping,
      appliedMapping: {
        ...mapping.appliedMapping,
        fieldMappings: { ...mapping.appliedMapping.fieldMappings, account: "Account" },
        accountMappings: { "10000001": "acct-2" },
        activityMappings: { BUY: ["Buy"], DEPOSIT: ["Deposit"] },
      },
      availableAccounts: [
        { id: "acct-1", name: "Chequing", currency: "USD", accountType: AccountType.CASH },
        { id: "acct-2", name: "Test", currency: "USD", accountType: AccountType.SECURITIES },
      ],
    };
    const buy = (account: string) => ["2024-01-15", "NEWCO", "2", "10", "Buy", account];
    const deposit = (account: string) => ["2024-01-15", "Corner Cafe", "", "", "Deposit", account];
    const accountIds = (rows: { accountId: string }[]) => rows.map((row) => row.accountId);

    function openFile(rows: string[][], details?: Record<string, object>, source = twoAccounts) {
      adapterMocks.parseStatement.mockResolvedValue({
        headers: ["Date", "Symbol", "Quantity", "Price", "Type", "Account"],
        rows,
        detectedConfig: { defaultCurrency: "USD" },
        errors: [],
        rowCount: rows.length,
      });
      listAccountsOf(source, details);
      return renderHook(() => useChatImportSession({ mapping: source }), {
        wrapper: createWrapper(),
      }).result;
    }

    it("asks for the unmatched account before it reads or checks any row", async () => {
      const result = openFile([buy("10000001"), buy("10000002"), buy("")]);
      await waitFor(() => expect(result.current.status).toBe("accounts"));

      expect(result.current.fileAccounts).toEqual([
        { reference: "10000001", count: 1 },
        { reference: "10000002", count: 1 },
        { reference: "", count: 1 },
      ]);
      // Matched, and naming no account: never the unmatched one.
      expect(result.current.accountChoices).toEqual({ "10000001": "acct-2", "": "acct-1" });
      expect(result.current.canConfirm).toBe(false);
      expect(adapterMocks.interpretStatement).not.toHaveBeenCalled();
      expect(adapterMocks.checkActivitiesImport).not.toHaveBeenCalled();
    });

    it("imports each row into the account chosen for it, and remembers the choices", async () => {
      const result = openFile([buy("10000001"), buy("10000002"), buy("")]);
      await waitFor(() => expect(result.current.status).toBe("accounts"));

      act(() =>
        result.current.chooseAccounts({
          "10000001": "acct-2",
          "10000002": "acct-2",
          "": "acct-1",
        }),
      );
      await waitFor(() => expect(result.current.status).toBe("ready"));
      expect(accountIds(result.current.drafts)).toEqual(["acct-2", "acct-2", "acct-1"]);

      await act(() => result.current.confirm());
      expect(accountIds(adapterMocks.importActivities.mock.calls[0][0].activities)).toContain(
        "acct-2",
      );
      expect(adapterMocks.saveAccountImportMapping).toHaveBeenCalledWith(
        expect.objectContaining({
          accountId: "acct-1",
          accountMappings: { "10000001": "acct-2", "10000002": "acct-2" },
        }),
      );
    });

    it("leaves out the rows of an account the user doesn't import", async () => {
      const result = openFile([buy("10000001"), buy("10000002")]);
      await waitFor(() => expect(result.current.status).toBe("accounts"));

      act(() => result.current.chooseAccounts({ "10000001": "acct-2", "10000002": DONT_IMPORT }));
      await waitFor(() => expect(result.current.status).toBe("ready"));

      expect(accountIds(result.current.drafts)).toEqual(["acct-2"]);
      const checked = adapterMocks.checkActivitiesImport.mock.calls[0][0].activities;
      expect(accountIds(checked)).toEqual(["acct-2"]);
      await act(() => result.current.confirm());
      const saved = adapterMocks.saveAccountImportMapping.mock.calls[0][0];
      expect(saved.accountMappings).toEqual({ "10000001": "acct-2" });
    });

    it("skips the question when an account number matches", async () => {
      const result = openFile([buy("10000001"), buy("10000002")], {
        "acct-1": { accountNumber: "1000 0002" },
      });
      await waitFor(() => expect(result.current.status).toBe("ready"));
      expect(accountIds(result.current.drafts)).toEqual(["acct-2", "acct-1"]);
    });

    it("uses the account column the tool names when it drops the tool's other columns", async () => {
      const source: ImportCsvMappingOutput = {
        ...twoAccounts,
        appliedMapping: {
          ...twoAccounts.appliedMapping,
          fieldMappings: { date: "Date", amount: "Amount", description: "Memo", account: "Ledger" },
          accountMappings: {},
        },
      };
      adapterMocks.parseStatement.mockResolvedValue({
        headers: ["Date", "Amount", "Memo", "Ledger"],
        rows: [
          ["2024-01-15", "5", "Pay", "10000001"],
          ["2024-01-15", "6", "Pay", "10000002"],
        ],
        detectedConfig: { defaultCurrency: "USD" },
        errors: [],
        rowCount: 2,
      });
      listAccountsOf(source);
      const { result } = renderHook(() => useChatImportSession({ mapping: source }), {
        wrapper: createWrapper(),
      });
      await waitFor(() => expect(result.current.status).toBe("accounts"));

      act(() => result.current.chooseAccounts({ "10000001": "acct-1", "10000002": "acct-2" }));
      await waitFor(() => expect(result.current.status).toBe("ready"));
      expect(accountIds(result.current.drafts)).toEqual(["acct-1", "acct-2"]);
    });

    it("finds the accounts of a credit card export a built-in importer reads", async () => {
      const cards = ["Test", "Second card"];
      adapterMocks.parseStatement.mockResolvedValue({
        headers: ["transaction_date", "account_name", "transaction_type", "merchant", "amount"],
        rows: cards.map((card) => ["2026-02-02", card, "Purchase", "Corner Grocer", "-5.00"]),
        detectedConfig: { defaultCurrency: "USD" },
        errors: [],
        rowCount: cards.length,
      });
      const source: ImportCsvMappingOutput = {
        ...twoAccounts,
        importer: "wealthsimple",
        appliedMapping: { ...twoAccounts.appliedMapping, fieldMappings: {}, accountMappings: {} },
      };
      listAccountsOf(source);
      const { result } = renderHook(() => useChatImportSession({ mapping: source }), {
        wrapper: createWrapper(),
      });
      await waitFor(() => expect(result.current.status).toBe("accounts"));
      expect(result.current.fileAccounts.map(({ reference }) => reference)).toEqual(cards);
      expect(result.current.accountChoices.Test).toBe("acct-2");
    });

    it("keeps an account column the saved mapping ignores", async () => {
      const result = openFile([buy("10000001"), buy("10000002")], undefined, {
        ...twoAccounts,
        accountId: "acct-2",
        appliedMapping: {
          ...twoAccounts.appliedMapping,
          fieldMappings: { ...twoAccounts.appliedMapping.fieldMappings, account: "" },
          accountMappings: {},
        },
      });
      await waitFor(() => expect(result.current.status).toBe("ready"));
      expect(accountIds(result.current.drafts)).toEqual(["acct-2", "acct-2"]);

      await act(() => result.current.confirm());
      const saved = adapterMocks.saveAccountImportMapping.mock.calls[0][0];
      expect(saved.fieldMappings.account).toBe("");
    });

    it("puts a file naming one unmatched account in the account the import is for", async () => {
      const result = openFile([deposit("10000009")]);
      await waitFor(() => expect(result.current.status).toBe("ready"));
      expect(accountIds(result.current.drafts)).toEqual(["acct-1"]);
    });

    it("reads the file for the type of the accounts chosen, each time they change", async () => {
      const result = openFile([buy("10000001"), buy("10000002")]);
      await waitFor(() => expect(result.current.status).toBe("accounts"));

      act(() => result.current.chooseAccounts({ "10000001": "acct-1", "10000002": "acct-1" }));
      await waitFor(() => expect(result.current.status).toBe("ready"));
      expect(result.current.importProfile.kind).toBe("transaction");
      expect(result.current.drafts[0].symbol).toBeUndefined();

      // Back to investments: the tool's mapping is read again in full.
      act(() => result.current.changeAccounts());
      act(() => result.current.chooseAccounts({ "10000001": "acct-2", "10000002": "acct-2" }));
      await waitFor(() => expect(result.current.status).toBe("ready"));
      expect(result.current.importProfile.kind).toBe("investment");
      expect(result.current.drafts[1]).toMatchObject({
        accountId: "acct-2",
        activityType: "BUY",
        symbol: "NEWCO",
        quantity: "2",
        status: "valid",
      });
      expect(adapterMocks.parseStatement).toHaveBeenCalledTimes(1);
    });

    it("moves rows to another account in review, and marks a refund as outside money", async () => {
      const merchantRefund = (account: string) => [
        "2024-01-15",
        "",
        "",
        "",
        "Merchant Refund",
        account,
      ];
      const result = openFile(
        [1, 2, 3].map(() => merchantRefund("10000001")),
        undefined,
        {
          ...twoAccounts,
          appliedMapping: {
            ...twoAccounts.appliedMapping,
            activityMappings: { CREDIT: ["Merchant Refund"] },
          },
        },
      );
      await waitFor(() => expect(result.current.status).toBe("ready"));

      act(() => result.current.bulkSetAccount([0], "acct-1"));
      act(() => result.current.editDraft(1, { accountId: "acct-1" }));

      expect(accountIds(result.current.drafts)).toEqual(["acct-1", "acct-1", "acct-2"]);
      expect(result.current.drafts.map((draft) => draft.isExternal)).toEqual([
        true,
        true,
        undefined,
      ]);
    });

    it("keeps the rows and their edits when the accounts stay as they were", async () => {
      const result = openFile([buy("10000001")]);
      await waitFor(() => expect(result.current.status).toBe("ready"));
      act(() => result.current.skipRow(0));

      act(() => result.current.changeAccounts());
      expect(result.current.status).toBe("accounts");
      act(() => result.current.keepAccounts());

      expect(result.current.status).toBe("ready");
      expect(result.current.drafts[0].status).toBe("skipped");
      expect(adapterMocks.interpretStatement).toHaveBeenCalledTimes(1);
    });
  });

  describe("held error language changes", () => {
    beforeEach(async () => {
      i18n.addResourceBundle("zh", "ai", zhAi, true, true);
      await i18n.changeLanguage("en");
    });
    afterEach(async () => {
      await act(() => i18n.changeLanguage("en"));
    });

    function workCalls() {
      return [
        adapterMocks.parseStatement,
        adapterMocks.checkActivitiesImport,
        adapterMocks.previewImportAssets,
        adapterMocks.createAsset,
        adapterMocks.importActivities,
        adapterMocks.saveAccountImportMapping,
        adapterMocks.updateToolResult,
      ].map((mock) => mock.mock.calls.length);
    }

    async function expectHeldError(
      result: { current: ReturnType<typeof useChatImportSession> },
      english: string,
      chinese: string,
    ) {
      await waitFor(() => expect(result.current.error).toBe(english));
      const calls = workCalls();
      const drafts = result.current.drafts;
      const status = result.current.status;
      const revalidate = result.current.revalidate;
      const confirm = result.current.confirm;
      await act(() => i18n.changeLanguage("zh"));
      expect(result.current.error).toBe(chinese);
      await act(() => i18n.changeLanguage("en"));
      expect(result.current.error).toBe(english);
      expect(workCalls()).toEqual(calls);
      expect(result.current.drafts).toBe(drafts);
      expect(result.current.status).toBe(status);
      expect(result.current.revalidate).toBe(revalidate);
      expect(result.current.confirm).toBe(confirm);
    }

    it.each(["missingCsv", "emptyCsv", "prepareFailed"] as const)(
      "retranslates an already-held %s initialization error without parsing again",
      async (key) => {
        const currentMapping = key === "missingCsv" ? { ...mapping, csvContent: "" } : mapping;
        if (key === "emptyCsv") {
          adapterMocks.parseStatement.mockResolvedValueOnce({
            headers: [],
            rows: [],
            detectedConfig: {},
          });
        } else if (key === "prepareFailed") {
          adapterMocks.parseStatement.mockRejectedValueOnce({ code: "unexpected" });
        }
        const { result } = renderHook(() => useChatImportSession({ mapping: currentMapping }), {
          wrapper: createWrapper(),
        });
        await expectHeldError(result, enAi.importSessionErrors[key], zhAi.importSessionErrors[key]);
        expect(adapterMocks.parseStatement).toHaveBeenCalledTimes(key === "missingCsv" ? 0 : 1);
      },
    );

    it.each(["nothing", "allInvalid", "revalidateFailed", "importFailed"] as const)(
      "retranslates an already-held %s action error without repeating work",
      async (key) => {
        const { result } = renderHook(() => useChatImportSession({ mapping }), {
          wrapper: createWrapper(),
        });
        await waitFor(() => expect(result.current.status).toBe("ready"));
        if (key === "nothing") {
          act(() => result.current.skipRow(0));
        } else if (key === "allInvalid") {
          adapterMocks.checkActivitiesImport.mockResolvedValueOnce([
            { lineNumber: 1, isValid: false, errors: { general: ["Backend diagnostic"] } },
          ]);
        } else if (key === "revalidateFailed") {
          adapterMocks.checkActivitiesImport.mockRejectedValueOnce({ code: "unexpected" });
        } else {
          adapterMocks.importActivities.mockRejectedValueOnce({ code: "unexpected" });
        }
        await act(async () => {
          if (key === "revalidateFailed") await result.current.revalidate();
          else await result.current.confirm();
        });
        await expectHeldError(result, enAi.importSessionErrors[key], zhAi.importSessionErrors[key]);
      },
    );

    it.each([
      { name: "missing summary", response: {}, raw: undefined },
      { name: "null summary", response: { summary: null }, raw: undefined },
      {
        name: "undefined error",
        response: { summary: { success: false, imported: 0, errorMessage: undefined } },
        raw: undefined,
      },
      {
        name: "missing error",
        response: { summary: { success: false, imported: 0 } },
        raw: undefined,
      },
      {
        name: "null error",
        response: { summary: { success: false, imported: 0, errorMessage: null } },
        raw: undefined,
      },
      {
        name: "failure with imported rows",
        response: { summary: { success: false, imported: 1 } },
        raw: undefined,
      },
      {
        name: "success with zero rows",
        response: { summary: { success: true, imported: 0 } },
        raw: undefined,
      },
      ...[
        "",
        "   ",
        "ai:importSessionErrors.reviewAndRetry",
        "Provider detail: row 7 rejected.",
        "Import failed. Review the errors and try again.",
      ].map((raw) => ({
        name: `raw error ${JSON.stringify(raw)}`,
        response: { summary: { success: false, imported: 0, errorMessage: raw } },
        raw,
      })),
    ])(
      "retains a failed-import summary message across language changes: $name",
      async ({ response, raw }) => {
        adapterMocks.importActivities.mockResolvedValueOnce({
          ...response,
          activities: [
            { lineNumber: 1, isValid: false, errors: { general: ["Provider row diagnostic"] } },
          ],
        });
        const markToolResult = vi.fn().mockResolvedValue(true);
        const { result } = renderHook(() => useChatImportSession({ mapping, markToolResult }), {
          wrapper: createWrapper(),
        });
        await waitFor(() => expect(result.current.status).toBe("ready"));
        await act(() => result.current.confirm());
        expect(markToolResult).not.toHaveBeenCalled();
        await expectHeldError(
          result,
          raw ?? enAi.importSessionErrors.reviewAndRetry,
          raw ?? zhAi.importSessionErrors.reviewAndRetry,
        );
        expect(enAi.importSessionErrors.reviewAndRetry).toBe(
          "Import failed. Review the errors and try again.",
        );
        expect(result.current.status).toBe("error");
        expect(result.current.submitted).toBe(false);
        expect(result.current.drafts[0].errors.general).toEqual(["Provider row diagnostic"]);
        expect(adapterMocks.importActivities).toHaveBeenCalledTimes(1);
        expect(adapterMocks.saveAccountImportMapping).not.toHaveBeenCalled();
        expect(adapterMocks.updateToolResult).not.toHaveBeenCalled();
      },
    );

    it.each(["initialization", "revalidation", "submission"] as const)(
      "preserves raw Error and key-looking string diagnostics from %s",
      async (phase) => {
        for (const diagnostic of [
          new Error("Provider's raw diagnostic"),
          new Error("ai:importSessionErrors.nothing"),
          "ai:importSessionErrors.nothing",
        ]) {
          if (phase === "initialization")
            adapterMocks.parseStatement.mockRejectedValueOnce(diagnostic);
          const { result, unmount } = renderHook(() => useChatImportSession({ mapping }), {
            wrapper: createWrapper(),
          });
          if (phase !== "initialization") {
            await waitFor(() => expect(result.current.status).toBe("ready"));
            if (phase === "revalidation")
              adapterMocks.checkActivitiesImport.mockRejectedValueOnce(diagnostic);
            else adapterMocks.importActivities.mockRejectedValueOnce(diagnostic);
            await act(async () => {
              if (phase === "revalidation") await result.current.revalidate();
              else await result.current.confirm();
            });
          }
          const raw = diagnostic instanceof Error ? diagnostic.message : diagnostic;
          const fallbackKey = phase === "revalidation" ? "revalidateFailed" : "importFailed";
          const passesThrough = diagnostic instanceof Error || phase === "initialization";
          await expectHeldError(
            result,
            passesThrough ? raw : enAi.importSessionErrors[fallbackKey],
            passesThrough ? raw : zhAi.importSessionErrors[fallbackKey],
          );
          unmount();
        }
      },
    );
  });

  it("carries local row-error provenance through edits and backend merges without sending it", async () => {
    const currentMapping: ImportCsvMappingOutput = {
      ...mapping,
      accountId: "",
      appliedMapping: { ...mapping.appliedMapping, accountId: "" },
      availableAccounts: [
        ...mapping.availableAccounts,
        { id: "acct-2", name: "Second", currency: "USD" },
      ],
    };
    listAccountsOf(currentMapping);
    const { result } = renderHook(() => useChatImportSession({ mapping: currentMapping }), {
      wrapper: createWrapper(),
    });
    await waitFor(() => expect(result.current.status).toBe("accounts"));
    act(() => result.current.chooseAccounts({ "": "acct-1" }));
    await waitFor(() => expect(result.current.status).toBe("ready"));

    act(() => result.current.editDraft(0, { activityDate: "" }));
    const localError = result.current.drafts[0].errors.activityDate[0];
    expect(result.current.drafts[0].localErrorMessages?.activityDate).toEqual([
      { key: "activity:validation.date_is_required", originalMessage: localError },
    ]);
    act(() => result.current.bulkSkip([0]));
    act(() => result.current.bulkUnskip([0]));
    expect(result.current.drafts[0].localErrorMessages?.activityDate?.[0].originalMessage).toBe(
      localError,
    );
    adapterMocks.checkActivitiesImport.mockResolvedValueOnce([
      {
        lineNumber: 1,
        isValid: false,
        errors: { activityDate: ["ai:importSessionErrors.nothing"] },
      },
    ]);
    await act(() => result.current.revalidate());
    expect(result.current.drafts[0].errors.activityDate).toEqual([
      localError,
      "ai:importSessionErrors.nothing",
    ]);
    expect(result.current.drafts[0].localErrorMessages?.activityDate).toHaveLength(1);
    for (const call of adapterMocks.checkActivitiesImport.mock.calls) {
      for (const activity of call[0].activities)
        expect(activity).not.toHaveProperty("localErrorMessages");
    }
    act(() => result.current.editDraft(0, { activityDate: "2024-01-15" }));
    expect(result.current.drafts[0].errors.activityDate).toBeUndefined();
    expect(result.current.drafts[0].localErrorMessages?.activityDate).toBeUndefined();
  });
});
