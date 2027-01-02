import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, expect, it, vi } from "vitest";

import {
  checkActivitiesImport,
  getAccountImportMapping,
  getAccounts,
  interpretStatement,
  listImportTemplates,
  parseStatement,
} from "@/adapters";
import { ActivityType, ImportFormat } from "@/lib/constants";
import type { Account, ImportTemplateData, InterpretedActivity } from "@/lib/types";
import { render, screen, waitFor } from "@/test/render";
import { ActivityImportPageV2 } from "./activity-import-page";
import { getActivityImportProfileForAccountType } from "./utils/activity-import-profile";
import {
  createDefaultActivityMapping,
  createDefaultActivityTemplate,
} from "./utils/default-activity-template";

const { cash, savings } = vi.hoisted(() => {
  const account = {
    accountType: "CASH",
    currency: "USD",
    isDefault: false,
    isActive: true,
    isArchived: false,
    trackingMode: "TRANSACTIONS",
    createdAt: new Date(0),
    updatedAt: new Date(0),
  } as const;
  return {
    cash: { ...account, id: "cash", name: "Cash" } satisfies Account,
    savings: { ...account, id: "savings", name: "Savings" } satisfies Account,
  };
});

vi.mock("@/adapters", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/adapters")>()),
  logger: { error: vi.fn(), warn: vi.fn(), info: vi.fn(), debug: vi.fn() },
  getAccounts: vi.fn(),
  getAccountImportMapping: vi.fn(),
  listImportTemplates: vi.fn(),
  linkAccountTemplate: vi.fn().mockResolvedValue(undefined),
  parseStatement: vi.fn(),
  interpretStatement: vi.fn(),
  checkActivitiesImport: vi.fn(),
}));
vi.mock("@/hooks/use-platform", () => ({
  usePlatform: () => ({ isMobile: false, isAndroid: false, isTauri: false }),
  useIsMobileViewport: () => false,
}));
vi.mock("@/components/account-selector", () => ({ AccountSelector: () => null }));
vi.mock("./components/csv-file-viewer", () => ({ CSVFileViewer: () => null }));
vi.mock("./components/import-review-grid", () => ({
  ImportReviewGrid: () => <div data-testid="review-grid" />,
}));

// Saved during an import into Savings, then linked to Cash. Memo is a column
// the next file doesn't have.
const template: ImportTemplateData = {
  ...createDefaultActivityTemplate(getActivityImportProfileForAccountType("CASH")),
  id: "bank-export",
  name: "Bank export",
  scope: "USER",
  fieldMappings: {
    [ImportFormat.DATE]: "Date",
    [ImportFormat.ACTIVITY_TYPE]: "Type",
    [ImportFormat.AMOUNT]: "Value",
    [ImportFormat.PAYEE]: "Counterparty",
    [ImportFormat.NOTES]: "Memo",
  },
  accountMappings: { "": savings.id },
};

const headers = ["Date", "Type", "Value", "Counterparty"];
const rows = [["2026-01-15", "DEPOSIT", "10.00", "Example A"]];
const deposit: InterpretedActivity = {
  sourceRow: 0,
  lineNumber: 1,
  date: "2026-01-15T00:00:00.000Z",
  activityType: ActivityType.DEPOSIT,
  amount: "10.00",
  accountId: null,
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
  fee: null,
  tax: null,
  fxRate: null,
  currency: null,
  description: null,
  payee: "Example A",
  comment: null,
  isExternal: null,
  sourceRecordId: null,
};

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(getAccountImportMapping).mockResolvedValue({
    ...createDefaultActivityMapping(cash.id),
    templateId: template.id,
  });
  vi.mocked(listImportTemplates).mockResolvedValue([template]);
  vi.mocked(parseStatement).mockImplementation(async (_file, config) => ({
    headers,
    rows,
    detectedConfig: config,
    errors: [],
    rowCount: rows.length,
  }));
  vi.mocked(interpretStatement).mockResolvedValue({ activities: [deposit], diagnostics: [] });
  vi.mocked(checkActivitiesImport).mockImplementation(async ({ activities }) => activities);
});

it.each([{ accountsLoad: "before the template" }, { accountsLoad: "after the template" }])(
  "imports into the selected account with a template saved in another, accounts loading $accountsLoad",
  async ({ accountsLoad }) => {
    let loadAccounts: () => void = () => undefined;
    if (accountsLoad === "before the template") {
      vi.mocked(getAccounts).mockResolvedValue([cash, savings]);
    } else {
      vi.mocked(getAccounts).mockReturnValue(
        new Promise((resolve) => {
          loadAccounts = () => resolve([cash, savings]);
        }),
      );
    }

    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const { container } = render(
      <MemoryRouter initialEntries={[`/import?account=${cash.id}`]}>
        <QueryClientProvider client={queryClient}>
          <ActivityImportPageV2 />
        </QueryClientProvider>
      </MemoryRouter>,
    );
    await waitFor(() => expect(listImportTemplates).toHaveBeenCalled());
    await waitFor(() => expect(getAccountImportMapping).toHaveBeenCalled());
    await act(async () => loadAccounts());

    const input = container.querySelector<HTMLInputElement>('input[type="file"]');
    if (!input) throw new Error("CSV file input not found");
    const user = userEvent.setup();
    const csv = [headers, ...rows].map((row) => row.join(",")).join("\n");
    await user.upload(input, new File([csv], "bank.csv", { type: "text/csv" }));
    await user.click(await screen.findByRole("button", { name: "Configure Mapping" }));
    await user.click(await screen.findByRole("button", { name: "Review Transactions" }));

    await waitFor(() => expect(checkActivitiesImport).toHaveBeenCalled());
    const { activities } = vi.mocked(checkActivitiesImport).mock.lastCall?.[0] ?? {};
    expect(activities?.map((activity) => activity.accountId)).toEqual([cash.id]);
    const fieldMappings = vi.mocked(interpretStatement).mock.lastCall?.[1].mapping.fieldMappings;
    expect(fieldMappings).toMatchObject({ [ImportFormat.PAYEE]: "Counterparty" });
    expect(fieldMappings).not.toHaveProperty(ImportFormat.NOTES);
  },
);

it("sends a file's only account to the account chosen in Upload", async () => {
  const accountHeaders = ["account", "date", "activityType", "amount"];
  const accountRows = [["WK0000009CAD", "2026-01-15", "DEPOSIT", "10.00"]];
  vi.mocked(getAccounts).mockResolvedValue([cash, savings]);
  vi.mocked(getAccountImportMapping).mockRejectedValue(new Error("no saved mapping"));
  vi.mocked(listImportTemplates).mockResolvedValue([]);
  vi.mocked(parseStatement).mockImplementation(async (_file, config) => ({
    headers: accountHeaders,
    rows: accountRows,
    detectedConfig: config,
    errors: [],
    rowCount: accountRows.length,
  }));
  vi.mocked(interpretStatement).mockResolvedValue({
    activities: [{ ...deposit, accountId: "WK0000009CAD", payee: null }],
    diagnostics: [],
  });

  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const { container } = render(
    <MemoryRouter initialEntries={[`/import?account=${savings.id}`]}>
      <QueryClientProvider client={queryClient}>
        <ActivityImportPageV2 />
      </QueryClientProvider>
    </MemoryRouter>,
  );
  const input = container.querySelector<HTMLInputElement>('input[type="file"]');
  if (!input) throw new Error("CSV file input not found");
  const user = userEvent.setup();
  const csv = [accountHeaders, ...accountRows].map((row) => row.join(",")).join("\n");
  await user.upload(input, new File([csv], "bank.csv", { type: "text/csv" }));
  await user.click(await screen.findByRole("button", { name: "Configure Mapping" }));
  // Nothing to assign: the next step is open straight away.
  await user.click(await screen.findByRole("button", { name: "Review Transactions" }));

  await waitFor(() => expect(checkActivitiesImport).toHaveBeenCalled());
  const { activities } = vi.mocked(checkActivitiesImport).mock.lastCall?.[0] ?? {};
  expect(activities?.map((activity) => activity.accountId)).toEqual([savings.id]);
});
