/**
 * Writes the TS-versus-Rust parity fixtures for the statement interpreter.
 * It runs the TypeScript converter (`createDraftActivities`) over the Default
 * template, the seeded system templates, the E2E CSV fixtures and generated
 * tables, and saves inputs and expected rows for core's parity test.
 *
 * Run once per timezone:
 *   TZ=America/Toronto GENERATE_STATEMENT_PARITY=1 pnpm --filter frontend exec vitest run src/pages/activity/import/utils/statement-parity.generate.test.ts
 *   TZ=Europe/Berlin GENERATE_STATEMENT_PARITY=1 pnpm --filter frontend exec vitest run src/pages/activity/import/utils/statement-parity.generate.test.ts
 */
import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";

import { computeFieldMappings } from "../hooks/use-import-mapping";
import {
  CASH_TRANSACTION_IMPORT_PROFILE,
  DEFAULT_ACTIVITY_IMPORT_PROFILE,
  isTransactionImportProfile,
  mergeActivityMappingsForImportProfile,
  type ActivityImportProfile,
} from "./activity-import-profile";
import { createDefaultActivityTemplate } from "./default-activity-template";
import { createDraftActivities } from "./draft-utils";

const currentDir = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(currentDir, "../../../../../../..");
const fixtureDir = path.join(repoRoot, "crates/core/tests/fixtures/statement-import-parity");
const DEFAULT_ACCOUNT = "__default__";
/** "Now" for date-fns: two-digit years and fields a pattern leaves out. */
const REFERENCE = { year: 2026, month: 12, day: 4, hour: 12 };

interface Mapping {
  fieldMappings: Record<string, string | string[]>;
  activityMappings: Record<string, string[]>;
  symbolMappings: Record<string, string>;
  symbolMappingMeta: Record<string, Record<string, string>>;
  skippedRowIndexes?: number[];
  ignoreAssetFields?: boolean;
}

interface ParitySettings {
  dateFormat: string;
  decimalSeparator: string;
  thousandsSeparator: string;
}

interface ParityCase {
  name: string;
  headers: string[];
  rows: string[][];
  mapping: Mapping;
  parseConfig: ParitySettings;
}

const AUTO: ParitySettings = {
  dateFormat: "auto",
  decimalSeparator: "auto",
  thousandsSeparator: "auto",
};

// ---------------------------------------------------------------------------
// Inputs
// ---------------------------------------------------------------------------

/** Plain RFC 4180 reading for the E2E fixtures; headers trimmed like parse_csv. */
function readCsv(text: string): { headers: string[]; rows: string[][] } {
  const firstLine = text.split(/\r?\n/, 1)[0] ?? "";
  const delimiter = firstLine.split(";").length > firstLine.split(",").length ? ";" : ",";
  const records: string[][] = [];
  let record: string[] = [];
  let field = "";
  let quoted = false;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (quoted) {
      if (c === '"' && text[i + 1] === '"') {
        field += '"';
        i++;
      } else if (c === '"') {
        quoted = false;
      } else {
        field += c;
      }
    } else if (c === '"') {
      quoted = true;
    } else if (c === delimiter) {
      record.push(field);
      field = "";
    } else if (c === "\n" || c === "\r") {
      if (c === "\r" && text[i + 1] === "\n") i++;
      record.push(field);
      field = "";
      if (record.some((value) => value !== "")) records.push(record);
      record = [];
    } else {
      field += c;
    }
  }
  record.push(field);
  if (record.some((value) => value !== "")) records.push(record);
  const [headers = [], ...rows] = records;
  return { headers: headers.map((header) => header.trim()), rows };
}

function systemTemplates(): { id: string; config: Mapping & { parseConfig?: ParitySettings } }[] {
  const sql = readFileSync(
    path.join(
      repoRoot,
      "crates/storage-sqlite/migrations/2026-03-19-000001_import_templates/up.sql",
    ),
    "utf8",
  );
  const templates: { id: string; config: Mapping & { parseConfig?: ParitySettings } }[] = [];
  const re =
    /VALUES \(\s*'(system_[a-z0-9_]+)',[\s\S]*?'CSV_ACTIVITY',[\s\S]*?\d+,\s*'((?:[^']|'')*)'/g;
  for (const match of sql.matchAll(re)) {
    templates.push({ id: match[1], config: JSON.parse(match[2].replace(/''/g, "'")) });
  }
  return templates;
}

/** Deterministic generator so the fixtures are reproducible. */
function rng(seed: number) {
  let state = seed >>> 0;
  return () => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    return state / 0x100000000;
  };
}

const DATES = [
  "2024-01-15",
  "2024-01-15T10:30:00",
  "2024-01-15T10:30:00Z",
  "2024-01-15T10:30:00.123+02:00",
  "2024-01-15 10:30",
  "2024-01-15 10:30:45",
  "01/15/2024",
  "15/01/2024",
  "05/06/2024",
  "5/6/24",
  "15.01.2024",
  "15-01-2024",
  "01-15-2024",
  "Jan 15, 2024",
  "15 Jan 2024",
  "January 15 2024",
  "15-Jan-2024",
  "Mon, 15 Jan 2024",
  "2024/01/15",
  "20240115",
  "1705312800",
  "1705312800000",
  "09/16/2026 as of 09/15/2026",
  "2026-03-08 02:30",
  "2026-03-29 02:30",
  "2026-11-01 01:30",
  "2026-10-25 02:30",
  "2024-01-15 10:30:00 AM",
  "1/15/2024 3:45 PM",
  "2024-02-30",
  "13/13/2024",
  "31/12/99",
  "12/31/69",
  "2024-W03-1",
  "2024-015",
  "Q1 2024",
  "FY2024",
  "  2024-01-15  ",
  "not a date",
  "",
];
const NUMBERS = [
  "10",
  "10.5",
  "1,234.56",
  "1.234,56",
  "1 234,56",
  "(123.45)",
  "-12",
  "+5",
  "$1,000.00",
  "€1.000,50",
  "1e3",
  "12.50 USD",
  "USD 12.50",
  "0",
  "0.00",
  "",
  "abc",
  "1,5",
  "1.5",
  "  7 ",
  "-0",
  ".5",
  "5.",
  "1'234.50",
  "12,345",
  "12.345",
  "1,234",
  "100%",
  "1.50",
  "0.000001",
];
const TYPES = [
  "BUY",
  "Buy",
  "SELL",
  "DIVIDEND",
  "Dividend",
  "INTEREST",
  "DEPOSIT",
  "WITHDRAWAL",
  "TRANSFER_IN",
  "TRANSFER_OUT",
  "FEE",
  "TAX",
  "SPLIT",
  "CREDIT",
  "ADJUSTMENT",
  "TRADE",
  "Trade",
  "FX Exchange",
  "Currency Conversion",
  "Transfer",
  "Money Movement",
  "INTERNAL SECURITY TRANSFER",
  "Internal Transfer",
  "Refund",
  "Cashback",
  "Reimbursement",
  "Buy to Open",
  "Sell to Close",
  "SELL_SHORT",
  "UNKNOWN THING",
  "",
];
const SUBTYPES = [
  "",
  "",
  "DRIP",
  "BUY",
  "SELL",
  "Buy to open",
  "REFUND",
  "staking reward",
  "dividend in kind",
  "BONUS",
  "random",
];
const SYMBOLS = [
  "AAPL",
  "MSFT",
  "",
  "  TSLA ",
  "bond:US037833DU14",
  "option:AAPL240119C00150000",
  "crypto: BTC",
  "Vanguard Total Stock Market Fund",
  "$CASH-USD",
  "CASH",
  "US0378331005",
  "AAPL240119C00150000",
  "BRK.B",
  "037833100",
  "-",
  "N/A",
];
const ISINS = ["", "", "US0378331005", "US0378331006", "IE00B4L5Y983"];
const CURRENCIES = ["", "USD", "CAD", " eur ", "GBp"];
const ACCOUNTS = ["", "", "acct-1", "Joint ", "TFSA"];
const COMMENTS = ["", " note ", "Refund for order"];
const FX_RATES = ["", "", "1.35", "0,74"];
const INSTRUMENT_TYPES = ["", "", "EQUITY", "stock", "bond", "crypto", "option", "garbage"];

const CANONICAL_HEADERS = [
  "Date",
  "Type",
  "Subtype",
  "Symbol",
  "ISIN",
  "Quantity",
  "Price",
  "Amount",
  "Currency",
  "Fee",
  "Tax",
  "Account",
  "Comment",
  "FX Rate",
  "Instrument Type",
];
const CANONICAL_FIELDS: Record<string, string> = {
  date: "Date",
  activityType: "Type",
  subtype: "Subtype",
  symbol: "Symbol",
  isin: "ISIN",
  quantity: "Quantity",
  unitPrice: "Price",
  amount: "Amount",
  currency: "Currency",
  fee: "Fee",
  tax: "Tax",
  account: "Account",
  comment: "Comment",
  fxRate: "FX Rate",
  instrumentType: "Instrument Type",
};

function defaultActivityMappings(profile: ActivityImportProfile = DEFAULT_ACTIVITY_IMPORT_PROFILE) {
  const mappings = createDefaultActivityTemplate(profile).activityMappings;
  return isTransactionImportProfile(profile)
    ? mergeActivityMappingsForImportProfile(mappings, profile)
    : mappings;
}

function randomRows(
  seed: number,
  count: number,
  pools: Partial<Record<string, string[]>>,
): string[][] {
  const next = rng(seed);
  const pick = (pool: string[]) => pool[Math.floor(next() * pool.length)];
  const columnPools: string[][] = [
    pools.date ?? DATES,
    pools.type ?? TYPES,
    SUBTYPES,
    SYMBOLS,
    ISINS,
    pools.number ?? NUMBERS,
    pools.number ?? NUMBERS,
    pools.number ?? NUMBERS,
    CURRENCIES,
    pools.number ?? NUMBERS,
    pools.number ?? NUMBERS,
    ACCOUNTS,
    COMMENTS,
    FX_RATES,
    INSTRUMENT_TYPES,
  ];
  return Array.from({ length: count }, () => columnPools.map(pick));
}

function canonicalMapping(overrides: Partial<Mapping> = {}): Mapping {
  return {
    fieldMappings: CANONICAL_FIELDS,
    activityMappings: {
      ...defaultActivityMappings(),
      _SKIP_: ["Ignore me"],
      DEPOSIT: ["DEPOSIT", "Transfer", "Money Movement"],
      CREDIT: ["CREDIT", "Refund", "Cashback", "Reimbursement"],
      TRANSFER_IN: ["TRANSFER_IN", "Internal Transfer"],
    },
    symbolMappings: {},
    symbolMappingMeta: {},
    ...overrides,
  };
}

function cases(): ParityCase[] {
  const result: ParityCase[] = [];

  // E2E CSV fixtures with the Default template, as the wizard maps them.
  const e2eDir = path.join(repoRoot, "e2e/fixtures");
  for (const file of readdirSync(e2eDir)
    .filter((name) => name.endsWith(".csv"))
    .sort()) {
    const { headers, rows } = readCsv(readFileSync(path.join(e2eDir, file), "utf8"));
    result.push({
      name: `e2e/${file}`,
      headers,
      rows,
      mapping: {
        fieldMappings: computeFieldMappings(headers),
        activityMappings: defaultActivityMappings(),
        symbolMappings: {},
        symbolMappingMeta: {},
      },
      parseConfig: AUTO,
    });
  }

  // Seeded system templates over tables in their own headers and labels.
  systemTemplates().forEach((template, index) => {
    const fieldMappings = template.config.fieldMappings;
    const headers = Array.from(
      new Set(
        Object.values(fieldMappings).flatMap((value) => (Array.isArray(value) ? value : [value])),
      ),
    );
    const labels = Object.values(template.config.activityMappings).flat();
    const next = rng(1000 + index);
    const byField = Object.fromEntries(
      Object.entries(fieldMappings).flatMap(([field, value]) =>
        (Array.isArray(value) ? value : [value]).map((header) => [header, field]),
      ),
    );
    const cellFor = (field: string | undefined): string => {
      const pool =
        field === "date"
          ? DATES
          : field === "activityType"
            ? [...labels, ...labels, "Unmapped Label", ""]
            : field === "symbol"
              ? SYMBOLS
              : field === "currency"
                ? CURRENCIES
                : field === "comment" || field === "account"
                  ? COMMENTS
                  : field === "isin"
                    ? ISINS
                    : field === "subtype"
                      ? SUBTYPES
                      : field === "instrumentType"
                        ? INSTRUMENT_TYPES
                        : NUMBERS;
      return pool[Math.floor(next() * pool.length)];
    };
    const rows = Array.from({ length: 120 }, () =>
      headers.map((header) => cellFor(byField[header])),
    );
    result.push({
      name: `template/${template.id}`,
      headers,
      rows,
      mapping: {
        fieldMappings,
        activityMappings: template.config.activityMappings,
        symbolMappings: template.config.symbolMappings ?? {},
        symbolMappingMeta: template.config.symbolMappingMeta ?? {},
      },
      parseConfig: { ...AUTO, ...(template.config.parseConfig ?? {}) },
    });
  });

  // The Default template over generated tables, under each kind of setting.
  const settings: [string, ParitySettings][] = [
    ["auto", AUTO],
    ["comma-decimal", { ...AUTO, decimalSeparator: ",", thousandsSeparator: "." }],
    ["dot-decimal", { ...AUTO, decimalSeparator: ".", thousandsSeparator: "," }],
    ["no-thousands", { ...AUTO, decimalSeparator: ".", thousandsSeparator: "none" }],
    ["space-thousands", { ...AUTO, decimalSeparator: ",", thousandsSeparator: " " }],
    ["iso8601", { ...AUTO, dateFormat: "ISO8601" }],
    ["dmy", { ...AUTO, dateFormat: "DD/MM/YYYY" }],
    ["mdy-time", { ...AUTO, dateFormat: "MM/DD/YYYY hh:mm:ss A" }],
    ["dmy-yy", { ...AUTO, dateFormat: "DD.MM.YY" }],
    ["custom-month-name", { ...AUTO, dateFormat: "d MMM yyyy" }],
    ["custom-compact", { ...AUTO, dateFormat: "yyyyMMdd" }],
  ];
  settings.forEach(([name, parseConfig], index) => {
    result.push({
      name: `generated/${name}`,
      headers: CANONICAL_HEADERS,
      rows: randomRows(2000 + index, 150, {}),
      mapping: canonicalMapping(),
      parseConfig,
    });
  });

  // Columns that agree, so day/month order and decimal separators resolve.
  result.push({
    name: "generated/day-first-column",
    headers: CANONICAL_HEADERS,
    rows: randomRows(3001, 40, {
      date: ["15/01/2024", "05/06/2024", "1/2/2024", "28.02.2024", "3-4-2024 10:15"],
      number: ["1.234,56", "12,5", "1.000", "-3,25", "0,1"],
      type: ["BUY", "SELL", "DIVIDEND", "DEPOSIT", "TRADE"],
    }),
    mapping: canonicalMapping(),
    parseConfig: AUTO,
  });
  result.push({
    name: "generated/month-first-column",
    headers: CANONICAL_HEADERS,
    rows: randomRows(3002, 40, {
      date: ["01/15/2024", "05/06/2024", "1/2/2024", "12/31/2024 3:45 PM", "2/29/24"],
      number: ["1,234.56", "12.5", "1,000", "-3.25", "0.1"],
      type: ["BUY", "SELL", "DIVIDEND", "DEPOSIT", "TRADE"],
    }),
    mapping: canonicalMapping(),
    parseConfig: AUTO,
  });

  // Transaction-only profile: asset columns are not read.
  result.push({
    name: "generated/transaction-profile",
    headers: CANONICAL_HEADERS,
    rows: randomRows(3003, 80, {}),
    mapping: canonicalMapping({
      activityMappings: defaultActivityMappings(CASH_TRANSACTION_IMPORT_PROFILE),
      ignoreAssetFields: true,
    }),
    parseConfig: AUTO,
  });

  // Skipped rows, symbol mappings with listings, fallback columns, legacy labels.
  result.push({
    name: "targeted/mapping-features",
    headers: ["Date", "Type", "Symbol", "Alt Symbol", "Qty", "Price", "Amount", "Net", "Currency"],
    rows: [
      ["2024-01-15", "BUY", "APPLE INC", "", "10", "150", "", "", "USD"],
      ["2024-01-16", "Ignore me", "AAPL", "", "1", "1", "", "", ""],
      ["2024-01-17", "SELL", "", "MSFT", "5", "300", "", "1500", ""],
      ["2024-01-18", "DIVIDEND", "SHOP", "", "", "", "", "12.34", "CAD"],
      ["2024-01-19", "BUY", "ROYAL BANK", "", "2", "100", "", "", "CAD"],
      ["2024-01-20", "Dividend Reinvestment", "AAPL", "", "1", "150", "", "", ""],
      ["2024-01-21", "Dividend Reinvested", "AAPL", "", "1", "150", "", "", ""],
      ["2024-01-22", "BUY", "SKIPPED ROW", "", "1", "1", "", "", ""],
      ["2024-01-23", "Transfer Out Fee", "", "", "", "", "5", "", ""],
    ],
    mapping: {
      fieldMappings: {
        date: "Date",
        activityType: "Type",
        symbol: ["Symbol", "Alt Symbol"],
        quantity: "Qty",
        unitPrice: "Price",
        amount: ["Amount", "Net"],
        currency: "Currency",
      },
      activityMappings: {
        BUY: ["BUY", "Dividend Rei"],
        SELL: ["SELL"],
        DIVIDEND: ["DIVIDEND"],
        TRANSFER_OUT: ["TRANSFER_OUT"],
        FEE: ["TRANSFER_OUT_FEE"],
        _SKIP_: ["Ignore me"],
      },
      symbolMappings: { "APPLE INC": "AAPL", "ROYAL BANK": "RY" },
      symbolMappingMeta: {
        "APPLE INC": { exchangeMic: "XNAS", symbolName: "Apple Inc.", quoteCcy: "USD" },
        "ROYAL BANK": {
          exchangeMic: "XTSE",
          instrumentType: "EQUITY",
          quoteMode: "MARKET",
          providerId: "YAHOO",
          providerSymbol: "RY.TO",
        },
      },
      skippedRowIndexes: [7],
    },
    parseConfig: AUTO,
  });

  return result;
}

// ---------------------------------------------------------------------------
// Expected rows
// ---------------------------------------------------------------------------

function expectedRows(testCase: ParityCase) {
  const drafts = createDraftActivities(
    testCase.rows,
    testCase.headers,
    {
      fieldMappings: testCase.mapping.fieldMappings,
      activityMappings: testCase.mapping.activityMappings,
      symbolMappings: testCase.mapping.symbolMappings,
      accountMappings: {},
      symbolMappingMeta: testCase.mapping.symbolMappingMeta,
    },
    { ...testCase.parseConfig, defaultCurrency: "XXX" },
    DEFAULT_ACCOUNT,
    undefined,
    undefined,
    {
      importProfile: testCase.mapping.ignoreAssetFields
        ? CASH_TRANSACTION_IMPORT_PROFILE
        : DEFAULT_ACTIVITY_IMPORT_PROFILE,
      skippedRowIndexes: testCase.mapping.skippedRowIndexes,
    },
  );
  return drafts.map((draft) => {
    const isTransfer =
      draft.activityType === "TRANSFER_IN" || draft.activityType === "TRANSFER_OUT";
    const row: Record<string, unknown> = {
      sourceRow: draft.rowIndex,
      date: draft.activityDate,
      activityType: draft.activityType,
      subtype: draft.subtype,
      symbol: draft.symbol,
      symbolName: draft.symbolName,
      isin: draft.isin,
      instrumentType: draft.instrumentType,
      exchangeMic: draft.exchangeMic,
      quoteCcy: draft.quoteCcy,
      quoteMode: draft.quoteMode,
      providerId: draft.providerId,
      providerSymbol: draft.providerSymbol,
      quantity: draft.quantity,
      unitPrice: draft.unitPrice,
      amount: draft.amount,
      fee: draft.fee,
      tax: draft.tax,
      fxRate: draft.fxRate,
      currency: draft.currencySource === "csv" ? draft.currency : undefined,
      accountId: draft.accountId === DEFAULT_ACCOUNT ? undefined : draft.accountId,
      comment: draft.comment,
      isExternal: isTransfer ? draft.isExternal : undefined,
    };
    // Absent and empty fields are left out to keep the fixtures small.
    return Object.fromEntries(
      Object.entries(row).filter(([, value]) => value !== undefined && value !== null),
    );
  });
}

describe.skipIf(!process.env.GENERATE_STATEMENT_PARITY)("statement parity fixtures", () => {
  beforeAll(() => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(
      new Date(REFERENCE.year, REFERENCE.month - 1, REFERENCE.day, REFERENCE.hour, 0, 0),
    );
  });
  afterAll(() => {
    vi.useRealTimers();
  });

  it("writes inputs and expected rows for this timezone", () => {
    const timezone = process.env.TZ;
    expect(timezone, "run with TZ set").toBeTruthy();
    const all = cases();
    mkdirSync(fixtureDir, { recursive: true });
    const reference = `${REFERENCE.year}-${String(REFERENCE.month).padStart(2, "0")}-${String(REFERENCE.day).padStart(2, "0")}T${String(REFERENCE.hour).padStart(2, "0")}:00:00`;
    // One row per line keeps the fixtures small and their diffs readable.
    const lines = (items: unknown[]) => items.map((item) => JSON.stringify(item)).join(",\n");
    const caseText = all.map(({ rows, ...rest }) => {
      const head = JSON.stringify(rest).slice(0, -1);
      return `${head},"rows":[\n${lines(rows)}]}`;
    });
    writeFileSync(
      path.join(fixtureDir, "cases.json"),
      `{"reference":${JSON.stringify(reference)},"cases":[\n${caseText.join(",\n")}]}\n`,
    );
    const expectedText = all.map(
      (testCase) => `${JSON.stringify(testCase.name)}:[\n${lines(expectedRows(testCase))}]`,
    );
    writeFileSync(
      path.join(fixtureDir, `expected-${(timezone ?? "").replace(/\//g, "_")}.json`),
      `{"timezone":${JSON.stringify(timezone)},"expected":{\n${expectedText.join(",\n")}}}\n`,
    );
  });
});
