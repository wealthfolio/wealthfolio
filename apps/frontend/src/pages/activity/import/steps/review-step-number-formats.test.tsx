import { render, screen } from "@/test/render";
import { describe, expect, it, vi } from "vitest";

import type { DraftActivity } from "../context";
import { ReviewStep } from "./review-step";

const { useImportContextMock, accounts } = vi.hoisted(() => ({
  useImportContextMock: vi.fn(),
  accounts: [
    {
      id: "cash",
      name: "Cash",
      accountType: "CASH",
      currency: "USD",
      isActive: true,
    },
  ],
}));

vi.mock("../context", () => ({
  useImportContext: useImportContextMock,
  bulkForceImportDrafts: vi.fn(),
  bulkSetCurrency: vi.fn(),
  bulkSkipDrafts: vi.fn(),
  bulkUnskipDrafts: vi.fn(),
  updateDraft: vi.fn(),
}));
vi.mock("@/hooks/use-accounts", () => ({ useAccounts: () => ({ accounts }) }));
vi.mock("../components/import-review-grid", () => ({
  ImportReviewGrid: () => null,
}));

const headers = ["date", "activityType", "account", "amount", "symbol", "quantity", "unitPrice"];
const rawRow = ["2026-01-15", "DEPOSIT", "CSV-01", "10.00", "MSFT", "1,234", "1.00"];

const draft: DraftActivity = {
  rowIndex: 0,
  rawRow,
  activityDate: "2026-01-15",
  activityType: "DEPOSIT",
  amount: "10.00",
  currency: "USD",
  accountId: "cash",
  status: "valid",
  errors: {},
  warnings: {},
  isEdited: false,
};

describe("ReviewStep number-format check for a cash account", () => {
  it("leaves out the asset columns Mapping lists as unused", () => {
    useImportContextMock.mockReturnValue({
      dispatch: vi.fn(),
      validateDrafts: vi.fn(),
      state: {
        parsedRows: [rawRow],
        headers,
        mapping: {
          fieldMappings: {
            date: "date",
            activityType: "activityType",
            account: "account",
            amount: "amount",
            symbol: "symbol",
            quantity: "quantity",
            unitPrice: "unitPrice",
          },
          accountMappings: { "CSV-01": "cash" },
        },
        draftActivities: [draft],
        parseConfig: { decimalSeparator: "auto", thousandsSeparator: "auto" },
        isValidating: false,
        validationError: null,
        lastValidatedRevision: 1,
        draftRevision: 1,
        accountId: "",
      },
    });

    render(<ReviewStep />);
    expect(screen.queryByText("Check number formats")).toBeNull();
  });
});
