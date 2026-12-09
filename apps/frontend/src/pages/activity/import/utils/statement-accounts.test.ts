import { describe, expect, it } from "vitest";

import { ImportFormat } from "@/lib/constants";
import type { Account } from "@/lib/types";
import {
  buildStatementMapping,
  OFX_ACCOUNT_COLUMN,
  statementAccounts,
  statementAccountsResolved,
} from "./statement-accounts";

const headers = [OFX_ACCOUNT_COLUMN, "DTPOSTED", "TRNAMT"];
const rows = [
  ["5550001", "20260105", "-60.00"],
  ["5550001", "20260106", "-65.00"],
  ["4500000000001234", "20260107", "-23.40"],
];

const account = (id: string, name: string, accountNumber?: string) =>
  ({ id, name, accountNumber }) as unknown as Account;

describe("statementAccounts", () => {
  it("lists each account once, in file order, with its transactions", () => {
    expect(statementAccounts(headers, rows)).toEqual([
      { reference: "5550001", transactionCount: 2 },
      { reference: "4500000000001234", transactionCount: 1 },
    ]);
    expect(statementAccounts(["Date"], [["x"]])).toEqual([]);
  });
});

describe("buildStatementMapping", () => {
  it("maps a single-account statement to the account chosen in Upload", () => {
    const mapping = buildStatementMapping(
      [{ reference: "5550001", transactionCount: 2 }],
      "acct-chosen",
      [],
      null,
    );
    expect(mapping.fieldMappings).toEqual({ [ImportFormat.ACCOUNT]: OFX_ACCOUNT_COLUMN });
    expect(mapping.accountMappings).toEqual({ "5550001": "acct-chosen" });
  });

  it("leaves several accounts to assignment unless they match by number", () => {
    const sources = statementAccounts(headers, rows);
    const mapping = buildStatementMapping(
      sources,
      "acct-chosen",
      [account("acct-card", "Visa", "4500 0000 0000 1234")],
      null,
    );
    expect(mapping.accountMappings).toEqual({ "4500000000001234": "acct-card" });
    const valid = new Set(["acct-chosen", "acct-card"]);
    expect(statementAccountsResolved(sources, mapping.accountMappings, valid)).toBe(false);
    expect(
      statementAccountsResolved(
        sources,
        { ...mapping.accountMappings, "5550001": "acct-chosen" },
        valid,
      ),
    ).toBe(true);
  });

  it("keeps an earlier assignment", () => {
    const mapping = buildStatementMapping(statementAccounts(headers, rows), "", [], {
      ...buildStatementMapping([], "", [], null),
      accountMappings: { "5550001": "acct-a" },
    });
    expect(mapping.accountMappings).toEqual({ "5550001": "acct-a" });
  });

  it("doesn't count an assignment to an account that no longer exists", () => {
    expect(
      statementAccountsResolved(
        [{ reference: "5550001", transactionCount: 1 }],
        { "5550001": "deleted" },
        new Set(["acct-a"]),
      ),
    ).toBe(false);
  });
});
