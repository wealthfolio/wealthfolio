import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, expect, it, vi } from "vitest";

import { checkActivitiesImport, getAccounts, interpretStatement, parseStatement } from "@/adapters";
import { ActivityType, ImportFormat } from "@/lib/constants";
import type { Account, InterpretedActivity } from "@/lib/types";
import { render, screen, waitFor } from "@/test/render";
import { ActivityImportPageV2 } from "./activity-import-page";

const { cash, brokerage } = vi.hoisted(() => {
  const account = {
    currency: "USD",
    isDefault: false,
    isActive: true,
    isArchived: false,
    trackingMode: "TRANSACTIONS",
    createdAt: new Date(0),
    updatedAt: new Date(0),
  } as const;
  return {
    cash: { ...account, id: "cash", name: "Cash", accountType: "CASH" } satisfies Account,
    brokerage: {
      ...account,
      id: "brokerage",
      name: "Brokerage",
      accountType: "SECURITIES",
    } satisfies Account,
  };
});

vi.mock("@/adapters", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/adapters")>()),
  logger: { error: vi.fn(), warn: vi.fn(), info: vi.fn(), debug: vi.fn() },
  getAccounts: vi.fn(),
  getAccountImportMapping: vi.fn().mockRejectedValue(new Error("no saved mapping")),
  listImportTemplates: vi.fn().mockResolvedValue([]),
  parseStatement: vi.fn(),
  interpretStatement: vi.fn(),
  checkActivitiesImport: vi.fn(),
}));
vi.mock("@/hooks/use-platform", () => ({
  usePlatform: () => ({ isMobile: false, isAndroid: false, isTauri: false }),
  useIsMobileViewport: () => false,
}));
vi.mock("@/components/account-selector", () => ({
  AccountSelector: ({ setSelectedAccount }: { setSelectedAccount: (account: Account) => void }) => (
    <>
      <button onClick={() => setSelectedAccount(cash)}>Assign Cash</button>
      <button onClick={() => setSelectedAccount(brokerage)}>Assign Brokerage</button>
    </>
  ),
}));
vi.mock("./components/csv-file-viewer", () => ({ CSVFileViewer: () => null }));
vi.mock("./components/import-review-grid", () => ({
  ImportReviewGrid: () => <div data-testid="review-grid" />,
}));

const headers = ["date", "activityType", "account", "amount", "symbol", "quantity", "unitPrice"];
const deposit: InterpretedActivity = {
  sourceRow: 0,
  lineNumber: 1,
  date: "2026-01-15T00:00:00.000Z",
  activityType: ActivityType.DEPOSIT,
  amount: "10.00",
  accountId: "CSV-01",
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
  payee: null,
  comment: null,
  isExternal: null,
  sourceRecordId: null,
};

async function openMapping(csvHeaders: string[], rows: string[][]) {
  vi.mocked(parseStatement).mockImplementation(async (_file, config) => ({
    headers: csvHeaders,
    rows,
    detectedConfig: config,
    errors: [],
    rowCount: rows.length,
  }));
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const { container } = render(
    <MemoryRouter>
      <QueryClientProvider client={queryClient}>
        <ActivityImportPageV2 />
      </QueryClientProvider>
    </MemoryRouter>,
  );
  const input = container.querySelector<HTMLInputElement>('input[type="file"]');
  if (!input) throw new Error("CSV file input not found");
  const csv = [csvHeaders, ...rows]
    .map((row) => row.map((cell) => (cell.includes(",") ? `"${cell}"` : cell)).join(","))
    .join("\n");
  const user = userEvent.setup();
  await user.upload(input, new File([csv], "deposits.csv", { type: "text/csv" }));
  await user.click(await screen.findByRole("button", { name: "Configure Mapping" }));
  await screen.findByText("CSV-01", { selector: "span[title]" });
  await user.click(await screen.findByRole("button", { name: "Assign Cash" }));
  return user;
}

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(getAccounts).mockResolvedValue([cash, brokerage]);
  vi.mocked(checkActivitiesImport).mockImplementation(async ({ activities }) => activities);
});

// Each test drives the whole wizard: about 2.5 s alone, near 5 s in a full parallel run.
it("ignores the unused quantity column in Review after assigning the CSV to Cash", async () => {
  vi.mocked(interpretStatement).mockResolvedValue({ activities: [deposit], diagnostics: [] });
  const user = await openMapping(headers, [
    ["2026-01-15", "DEPOSIT", "CSV-01", "10.00", "MSFT", "1,234", "1.00"],
  ]);
  expect(await screen.findByText("3 of 7 columns not imported")).toBeInTheDocument();

  await user.click(screen.getByRole("button", { name: "Review Transactions" }));
  await screen.findByTestId("review-grid");
  expect(screen.queryByText("Check number formats")).not.toBeInTheDocument();
  expect(vi.mocked(interpretStatement).mock.lastCall?.[1].mapping.fieldMappings).not.toHaveProperty(
    ImportFormat.QUANTITY,
  );

  await user.click(screen.getByRole("button", { name: "Back" }));
  await user.click(await screen.findByText(cash.name, { selector: "[data-slot=badge]" }));
  await screen.findByRole("button", { name: "Assign Brokerage" });
  expect(screen.queryByText("3 of 7 columns not imported")).not.toBeInTheDocument();
}, 15_000);

it("omits a mapped payee from the CSV interpreter request after switching to Brokerage", async () => {
  vi.mocked(interpretStatement).mockResolvedValue({
    activities: [deposit, { ...deposit, sourceRow: 1, lineNumber: 2 }],
    diagnostics: [],
  });
  const user = await openMapping(
    [...headers, "payee"],
    [
      ["2026-01-15", "DEPOSIT", "CSV-01", "10.00", "", "", "", "Example A"],
      ["2026-01-15", "DEPOSIT", "CSV-01", "10.00", "", "", "", "Example B"],
    ],
  );
  await user.click(await screen.findByRole("combobox", { name: ImportFormat.PAYEE }));
  await user.click(await screen.findByRole("option", { name: "payee" }));

  await user.click(await screen.findByText(cash.name, { selector: "[data-slot=badge]" }));
  await user.click(await screen.findByRole("button", { name: "Assign Brokerage" }));
  expect(await screen.findByText("1 of 8 columns not imported")).toBeInTheDocument();

  await user.click(screen.getByRole("button", { name: "Review Assets" }));
  await waitFor(() => expect(interpretStatement).toHaveBeenCalledOnce());
  expect(vi.mocked(interpretStatement).mock.lastCall?.[1].mapping.fieldMappings).not.toHaveProperty(
    ImportFormat.PAYEE,
  );
}, 15_000);
