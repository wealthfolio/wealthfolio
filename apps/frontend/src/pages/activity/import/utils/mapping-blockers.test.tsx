import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import { useEffect } from "react";
import { describe, expect, it, vi } from "vitest";

import { AccountType, ActivityType, ImportFormat } from "@/lib/constants";
import type { Account } from "@/lib/types";
import { useStepValidation } from "../activity-import-page";
import {
  ImportProvider,
  setMapping,
  setParsedData,
  setSkippedRows,
  setStep,
  useImportContext,
} from "../context";
import { getActivityImportProfileForAccountType } from "./activity-import-profile";
import { createDefaultActivityMapping } from "./default-activity-template";
import { ACTIVITY_SKIP } from "./draft-utils";
import { getMappingBlockers, hasMappingBlockers, type MappingBlockers } from "./mapping-blockers";

// The page module pulls in the adapters; nothing here calls them
vi.mock("@/adapters", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/adapters")>()),
  getAccounts: vi.fn(),
  listImportTemplates: vi.fn(),
  parseStatement: vi.fn(),
}));

const profile = getActivityImportProfileForAccountType(AccountType.SECURITIES);
const accounts = [{ id: "account-1" }] as Account[];

const headers = [
  "date",
  "type",
  "symbol",
  "quantity",
  "price",
  "account",
  "isin",
  "fallbackAccount",
  "fallbackSymbol",
];
const fieldMappings = {
  [ImportFormat.DATE]: "date",
  [ImportFormat.ACTIVITY_TYPE]: "type",
  [ImportFormat.SYMBOL]: "symbol",
  [ImportFormat.QUANTITY]: "quantity",
  [ImportFormat.UNIT_PRICE]: "price",
};
const row = (overrides: Partial<Record<string, string>> = {}) =>
  headers.map(
    (header) =>
      overrides[header] ??
      {
        date: "2026-10-01",
        type: "buy",
        symbol: "AAPL",
        quantity: "1",
        price: "100",
        account: "",
        isin: "",
      }[header] ??
      "",
  );

interface Case {
  name: string;
  rows: string[][];
  fieldMappings?: Partial<Record<ImportFormat, string | string[]>>;
  symbolMappings?: Record<string, string>;
  accountMappings?: Record<string, string>;
  skippedRows?: number[];
  accountId?: string;
  expected: Partial<MappingBlockers>;
}

function Harness({ testCase }: { testCase: Case }) {
  const { state, dispatch } = useImportContext();
  const canProceed = useStepValidation(false, profile, accounts);

  useEffect(() => {
    dispatch(
      setMapping({
        ...createDefaultActivityMapping("account-1"),
        fieldMappings: { ...fieldMappings, ...testCase.fieldMappings },
        activityMappings: {
          [ActivityType.BUY]: ["buy"],
          [ActivityType.DEPOSIT]: ["deposit"],
          [ACTIVITY_SKIP]: ["note"],
        },
        symbolMappings: testCase.symbolMappings ?? {},
        accountMappings: testCase.accountMappings ?? {},
      }),
    );
    dispatch(setParsedData(headers, testCase.rows));
    dispatch(setSkippedRows(testCase.skippedRows ?? []));
    dispatch(setStep("mapping"));
  }, [dispatch, testCase]);

  if (!state.mapping || state.parsedRows.length === 0) return null;
  const blockers = getMappingBlockers({
    headers: state.headers,
    parsedRows: state.parsedRows,
    mapping: state.mapping,
    skippedRowIndexes: state.skippedRowIndexes,
    accountId: state.accountId,
    accountIds: new Set(accounts.map((account) => account.id)),
    importProfile: profile,
    selectedTemplateId: state.selectedTemplateId,
    detectedImporters: state.detectedImporters,
  });
  return (
    <>
      <output data-testid="can-proceed">{String(canProceed)}</output>
      <output data-testid="blockers">{JSON.stringify(blockers)}</output>
    </>
  );
}

async function check(testCase: Case) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const { unmount } = render(
    <QueryClientProvider client={queryClient}>
      <ImportProvider initialAccountId={testCase.accountId ?? "account-1"}>
        <Harness testCase={testCase} />
      </ImportProvider>
    </QueryClientProvider>,
  );
  const canProceed = (await screen.findByTestId("can-proceed")).textContent === "true";
  const blockers = JSON.parse(screen.getByTestId("blockers").textContent ?? "") as MappingBlockers;
  unmount();
  return { canProceed, blockers };
}

const cases: Case[] = [
  { name: "a fully mapped file", rows: [row()], expected: {} },
  ...["account", "missingAccount"].map((primary): Case => ({
    name: `a fallback account when the primary column is ${primary === "account" ? "blank" : "missing"}`,
    rows: [row({ fallbackAccount: "account-1" })],
    fieldMappings: { [ImportFormat.ACCOUNT]: [primary, "fallbackAccount"] },
    accountId: "",
    expected: {},
  })),
  ...["symbol", "missingSymbol"].map((primary): Case => ({
    name: `an invalid fallback symbol when the primary column is ${primary === "symbol" ? "blank" : "missing"}`,
    rows: [row({ symbol: "", fallbackSymbol: "NOT A TICKER" })],
    fieldMappings: { [ImportFormat.SYMBOL]: [primary, "fallbackSymbol"] },
    expected: { unresolvedSymbols: ["NOT A TICKER"] },
  })),
  {
    name: "a valid fallback ticker",
    rows: [row({ symbol: "", fallbackSymbol: "AAPL" })],
    fieldMappings: { [ImportFormat.SYMBOL]: ["symbol", "fallbackSymbol"] },
    expected: {},
  },
  {
    name: "a fallback account assigned by a saved lowercase alias",
    rows: [row({ fallbackAccount: "BROKER ALIAS" })],
    fieldMappings: { [ImportFormat.ACCOUNT]: ["account", "fallbackAccount"] },
    accountMappings: { "broker alias": "account-1" },
    expected: {},
  },
  {
    name: "a required field without a column",
    rows: [row()],
    fieldMappings: { [ImportFormat.QUANTITY]: "" },
    expected: { missingRequiredFields: [ImportFormat.QUANTITY] },
  },
  {
    name: "neither a price nor an amount column",
    rows: [row()],
    fieldMappings: { [ImportFormat.UNIT_PRICE]: "" },
    expected: { missingRequiredFields: [ImportFormat.UNIT_PRICE] },
  },
  {
    name: "no price column but an amount column",
    rows: [row()],
    fieldMappings: { [ImportFormat.UNIT_PRICE]: "", [ImportFormat.AMOUNT]: "price" },
    expected: {},
  },
  {
    name: "an activity type value without a type",
    rows: [row(), row({ type: "bonus units" })],
    expected: { unmappedActivityTypes: ["bonus units"] },
  },
  {
    name: "a symbol that needs resolving",
    rows: [row({ symbol: "FUND A DIRECT GROWTH" })],
    expected: { unresolvedSymbols: ["FUND A DIRECT GROWTH"] },
  },
  {
    name: "a Yahoo future or FX symbol",
    rows: [row({ symbol: "GC=F" }), row({ symbol: "EURUSD=X" })],
    expected: {},
  },
  {
    name: "a symbol resolved by a mapping",
    rows: [row({ symbol: "FUND A DIRECT GROWTH" })],
    symbolMappings: { "FUND A DIRECT GROWTH": "0P0000TEST" },
    expected: {},
  },
  {
    name: "a symbol resolved by its row's ISIN",
    rows: [row({ symbol: "FUND A DIRECT GROWTH", isin: "US0378331005" })],
    fieldMappings: { [ImportFormat.ISIN]: "isin" },
    expected: {},
  },
  {
    name: "a symbol on a cash row",
    rows: [row({ type: "deposit", symbol: "NOT A SYMBOL" })],
    expected: {},
  },
  {
    name: "an invalid fallback account on an activity mapped to Skip",
    rows: [row(), row({ type: "note", fallbackAccount: "unknown" })],
    fieldMappings: { [ImportFormat.ACCOUNT]: ["account", "fallbackAccount"] },
    expected: {},
  },
  {
    name: "an account value that is no account",
    rows: [row({ account: "unknown" }), row({ account: "account-1" })],
    fieldMappings: { [ImportFormat.ACCOUNT]: "account" },
    expected: { unmappedAccounts: ["unknown"] },
  },
  {
    name: "an account value assigned an account",
    rows: [row({ account: "unknown" })],
    fieldMappings: { [ImportFormat.ACCOUNT]: "account" },
    accountMappings: { unknown: "account-1" },
    expected: {},
  },
  {
    name: "blank account rows without a default account",
    rows: [row({ account: "account-1" }), row(), row()],
    fieldMappings: { [ImportFormat.ACCOUNT]: "account" },
    accountId: "",
    expected: { blankAccountRows: 2 },
  },
  {
    name: "blank account rows with the default account",
    rows: [row({ account: "account-1" }), row()],
    fieldMappings: { [ImportFormat.ACCOUNT]: "account" },
    expected: {},
  },
  {
    name: "no default account and no account column",
    rows: [row()],
    accountId: "",
    expected: { accountMissing: true },
  },
  {
    name: "every row skipped",
    rows: [row()],
    skippedRows: [0],
    expected: { noRowsIncluded: true },
  },
  {
    name: "a blocking row that is skipped",
    rows: [row(), row({ type: "bonus units", symbol: "NOT A SYMBOL" })],
    skippedRows: [1],
    expected: {},
  },
];

const none: MappingBlockers = {
  noRowsIncluded: false,
  accountMissing: false,
  accountColumnNotInFile: false,
  blankAccountRows: 0,
  unmappedAccounts: [],
  importerNotRecognized: false,
  missingRequiredFields: [],
  unmappedActivityTypes: [],
  unresolvedSymbols: [],
};

describe("what keeps the mapping step from going on", () => {
  it.each(cases)("names $name, as the wizard's Next button judges it", async (testCase) => {
    const { canProceed, blockers } = await check(testCase);
    expect(blockers).toEqual({ ...none, ...testCase.expected });
    // Every blocker holds Next back: the wizard goes on only when a case expects none
    const shouldProceed = Object.keys(testCase.expected).length === 0;
    expect(canProceed).toBe(shouldProceed);
    expect(hasMappingBlockers(blockers)).toBe(!shouldProceed);
  });
});
